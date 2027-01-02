//! PPS → PDF renderer: each `PagePresentation` becomes a page (page size
//! `width` x `height` points) in canonical top-left points mapped into PDF
//! user space (y flipped around the page height).
//!
//! Built on the `eikogram-pdf` crate's COS model and serializer. The
//! published 0.1.0 crate ships the document model, serializer and parser;
//! the file envelope (classic xref table + trailer) is assembled here from
//! the crate's [`eikogram_pdf::serialize_indirect`] output because 0.1.0's
//! `to_bytes` counts the subsection without the free object 0 row.
//!
//! [`render_pdf`] emits a single-page PDF. [`render_document`] emits one
//! multi-page PDF with a `/Pages` tree, a shared font dictionary, the
//! tagged structure tree (`/StructTreeRoot` + `/ParentTree`) built from the
//! marked-content ops, `/Outlines` from the recorded headings, a `/Info`
//! dictionary and an XMP `/Metadata` stream.
//!
//! Rendered:
//! * shape draws — rect, ellipse (four cubic Béziers), polygon and line —
//!   with fill/stroke colours resolved from `Style` (`fill_color`,
//!   `stroke_color`, `color`, `stroke_width`) through `resources.colours`
//!   and `#rgb`/`#rrggbb` values.
//! * path draws — `M`/`L`/`C`/`Q`/`Z`; quadratic curves become cubics.
//! * glyph text runs — text drawn at `baseline` with `size` in the font
//!   named by the resource, mapped to a standard-14 Type1 base font
//!   (Times, Helvetica, Courier with bold/italic variants; unknown names
//!   fall back to Helvetica). When [`RenderOptions::font_paths`] supplies a
//!   TrueType file for the run's font name, the font is subset and
//!   embedded as a Type0/CIDFontType2 Identity-H font and the text is
//!   emitted as 2-byte glyph ids. Language-localized glyph forms (`GSUB`
//!   `locl`) are selected from [`DocumentMetadata::lang`] (or
//!   [`RenderOptions::lang`] and a run style's `lang` extra) and applied
//!   before vertical `vrt2` / `vert` substitution. Per-glyph `Tm` positioning is used when
//!   `advances` matches the character count; otherwise one `Tj` at the
//!   baseline. Rotated runs and vertical (`ttb`) direction use 90° text
//!   matrices. Per-glyph offsets in PSM canonical coordinates (x right,
//!   y down) are converted to PDF user space and added to each glyph's
//!   `Tm` translation. Run decorations (`underline`, `overline`,
//!   `side-line`, `emphasis-dot`, `wavy`) are drawn in the run's own
//!   text-space frame, so they follow horizontal, vertical (`ttb` upright)
//!   and rotated runs alike.
//! * image draws — `ImageDraw` looks up its PPS image resource, embeds the
//!   raster as an `/Image` XObject (JPEG via `DCTDecode`, PNG re-encoded
//!   through `FlateDecode`, SVG rasterized with `rsvg-convert` when
//!   available) and paints it with `q … cm /Name Do Q`.
//! * marked content — `/Tag <</MCID n>> BDC` … `EMC` (balanced), with the
//!   occurrences feeding the document structure tree.
//! * layers — `BeginLayer`/`EndLayer` become `/OC /MCn BDC` … `EMC`
//!   (balanced, nested for nested layers); each distinct layer becomes an
//!   `/Type /OCG` object listed in the catalog `/OCProperties`, and each
//!   page's resources carry the `/Properties << /MCn n 0 R >>` mapping.
//!   `LayerResource.default_visible: Some(false)` places the OCG in `/OFF`
//!   instead of `/ON`.
//! * link annotations — `BeginAnnotation` with a `rect` and a text/`href`
//!   target become `/Subtype /Link` URI annotations on the page; structured
//!   `goto`/`dest` targets become GoTo actions pointing at a page
//!   destination.
//!
//! Constructs the renderer cannot express are skipped without failing the
//! render (missing or unparsable font/image files, JPEG2000 and unavailable
//! SVG rasterization, glyph-id-only runs without `text`, per-glyph offset
//! lists whose length cannot be mapped onto the run's glyphs, and non-link
//! annotations). They are reported as typed diagnostics in the
//! [`RenderReport`] returned by [`render_pdf_with_report`],
//! [`render_pdf_with_options_and_report`], [`render_document_with_report`]
//! and [`render_document_with_options_and_report`]; the legacy functions
//! return only the PDF bytes and discard the diagnostics.
//!
//! # Conformance profiles
//!
//! [`RenderOptions::conformance`] selects a conformance claim on the
//! document-level output (the default `None` emits the plain PDF 2.0 tagged
//! document):
//!
//! * PDF/A-4 (`PdfA4`, `PdfA4f`, `PdfA4e`) — XMP `pdfaid:part` 4 with
//!   `pdfaid:rev` 2020 and, for the `f`/`e` sub-variants,
//!   `pdfaid:conformance` `F`/`E`; a catalog `/OutputIntents` entry with an
//!   embedded sRGB IEC61966-2.1 ICC destination profile (required because
//!   page content uses DeviceRGB); a deterministic trailer `/ID`; the
//!   document information dictionary is omitted (PDF/A-4 only permits an
//!   Info dictionary with a `ModDate` entry); annotations carry the print
//!   flag `/F 4`; PDF/A-4f embeds an `arrolio.txt` file in the catalog
//!   `/Names /EmbeddedFiles` name tree.
//! * PDF/UA-2 (`PdfUa2`) — XMP `pdfuaid:part` 2 with `pdfuaid:rev` 2024;
//!   catalog `/Lang` (from [`DocumentMetadata::lang`], defaulting to `en`),
//!   `/ViewerPreferences << /DisplayDocTitle true >>`, `/MarkInfo
//!   << /Marked true >>`; structure elements declared in the PDF 2.0
//!   standard structure namespace `http://iso.org/pdf2/ssn` under a single
//!   `Document` root, with `Footnote` mapped to `FENote` and `H` to `H1`;
//!   pages carrying annotations declare `/Tabs /S`; annotations inside a
//!   marked-content sequence carry a `/StructParent` key and are attached
//!   to the enclosing structure element as `OBJR` children; outline
//!   destinations carry a structure destination (`/SD`).
//! * WTPDF 1.0 (`WtpdfReuse`, `WtpdfAccessibility`) — the PDF Declarations
//!   `pdfd:conformsTo` claim
//!   (`.../wtpdf#reuse1.0` / `.../wtpdf#accessibility1.0`) in XMP, plus the
//!   PDF 2.0 structure namespace, `Document` root, `/Lang`, `/MarkInfo`,
//!   display-title preference, `/Tabs`, annotation structure associations
//!   and structure destinations shared with PDF/UA-2; the Accessibility
//!   profile also carries the PDF/UA-2 identification.
//!
//! Every profile other than `None` requires embedded text fonts; runs that
//! fall back to a standard-14 Type1 font are reported as `ARO-RENDERER-002`
//! diagnostics in the [`RenderReport`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use eikogram_pdf::model::{Document, Value};

use crate::common::{PathOp, Point, Style};
use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, Severity,
};
use crate::error::{ModelError, Result};
use crate::font_embed::{EmbeddedFont, Embedder, TextEncoder};
use crate::pps::{
    decoration_side_above, effective_decorations, text_matrix_frame, AnnotationOpKind,
    AnnotationTarget, DrawBody, GlyphRun, ImageDraw, ImageFormat, ImageResource, Op,
    PagePresentation, PathDraw, ShapeDraw, ShapeKind,
};
use crate::psm::{Orientation, RunDecorationKind, TextDirection};

mod document;

pub(crate) use document::build_document_object;
pub use document::{
    render_document, render_document_with_options, render_document_with_options_and_report,
    render_document_with_report, DocumentMetadata, PdfPage,
};

/// Rendered PDF bytes plus the typed diagnostics emitted while rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderReport {
    pub bytes: Vec<u8>,
    pub diagnostics: Vec<Diagnostic>,
}

fn push_renderer_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    page: Option<u32>,
    code: &str,
    severity: Severity,
    message: String,
    path: Option<String>,
    extra: serde_json::Map<String, serde_json::Value>,
) {
    let source = DiagnosticSource::Structured(DiagnosticSourceObject {
        stage: Some(DiagnosticStage::Renderer),
        path,
        page,
        extra,
        ..DiagnosticSourceObject::default()
    });
    if let Ok(diagnostic) = Diagnostic::new(code, severity, message) {
        diagnostics.push(diagnostic.with_source(source));
    }
}

/// Conformance profile claimed by a rendered PDF document.
///
/// `None` (the default) emits the plain PDF 2.0 tagged document with no
/// conformance claim. The other variants add the XMP identification and
/// catalog entries required by the profile; see the module documentation
/// for the exact effects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PdfConformance {
    /// No conformance claim.
    #[default]
    None,
    /// PDF/A-4 (ISO 19005-4) base conformance (`pdfaid:part` 4).
    PdfA4,
    /// PDF/A-4f, the PDF/A-4 variant allowing embedded files.
    PdfA4f,
    /// PDF/A-4e, the PDF/A-4 engineering variant.
    PdfA4e,
    /// PDF/UA-2 (ISO 14289-2) accessibility conformance.
    PdfUa2,
    /// WTPDF 1.0 Reuse profile (veraPDF `wt1r`).
    WtpdfReuse,
    /// WTPDF 1.0 Accessibility profile (veraPDF `wt1a`).
    WtpdfAccessibility,
}

impl PdfConformance {
    /// Short profile label used in diagnostics, or `None` when no claim is
    /// made.
    fn label(self) -> Option<&'static str> {
        match self {
            PdfConformance::None => None,
            PdfConformance::PdfA4 => Some("pdfa4"),
            PdfConformance::PdfA4f => Some("pdfa4f"),
            PdfConformance::PdfA4e => Some("pdfa4e"),
            PdfConformance::PdfUa2 => Some("pdfua2"),
            PdfConformance::WtpdfReuse => Some("wtpdf1r"),
            PdfConformance::WtpdfAccessibility => Some("wtpdf1a"),
        }
    }

    /// Whether the structure tree is emitted in the PDF 2.0 standard
    /// structure namespace (with a single `Document` root).
    fn uses_pdf2_structure_namespace(self) -> bool {
        matches!(
            self,
            PdfConformance::PdfUa2
                | PdfConformance::WtpdfReuse
                | PdfConformance::WtpdfAccessibility
        )
    }

    /// Whether the profile requires all text fonts to be embedded.
    fn requires_embedded_fonts(self) -> bool {
        self.label().is_some()
    }

    /// Whether the profile is one of the PDF/A-4 variants.
    fn is_pdfa4(self) -> bool {
        matches!(
            self,
            PdfConformance::PdfA4 | PdfConformance::PdfA4f | PdfConformance::PdfA4e
        )
    }
}

/// A 1-based inclusive page range (`start..=end`). `end == u32::MAX` means
/// "through the last page" — the open-ended form `3-`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRange {
    pub start: u32,
    pub end: u32,
}

impl PageRange {
    pub fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    /// Parses a page range or single page: `N`, `N-M`, `N-` (to the last
    /// page) or `-M` (from page 1). Page numbers are 1-based and inclusive.
    pub fn parse(input: &str) -> Result<Self> {
        let text = input.trim();
        if text.is_empty() {
            return Err(Self::invalid(input));
        }
        if let Some((start_text, end_text)) = text.split_once('-') {
            if start_text.contains('-') || end_text.contains('-') {
                return Err(Self::invalid(input));
            }
            if start_text.trim().is_empty() && end_text.trim().is_empty() {
                return Err(Self::invalid(input));
            }
            let start = if start_text.trim().is_empty() {
                1
            } else {
                start_text
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| Self::invalid(input))?
            };
            let end = if end_text.trim().is_empty() {
                u32::MAX
            } else {
                end_text
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| Self::invalid(input))?
            };
            if start == 0 || end == 0 {
                return Err(Self::invalid(input));
            }
            if end != u32::MAX && end < start {
                return Err(ModelError::Validation(format!(
                    "invalid page range {input:?}: end page {end} precedes start page {start}"
                )));
            }
            Ok(Self { start, end })
        } else {
            let page = text.parse::<u32>().map_err(|_| Self::invalid(input))?;
            if page == 0 {
                return Err(Self::invalid(input));
            }
            Ok(Self {
                start: page,
                end: page,
            })
        }
    }

    /// Resolves the range against a document page count into a 0-based
    /// half-open `[start, end)` index pair, rejecting ranges outside the
    /// document.
    pub fn indices(&self, page_count: usize) -> Result<(usize, usize)> {
        let total = u32::try_from(page_count).unwrap_or(u32::MAX);
        let end = if self.end == u32::MAX {
            total
        } else {
            self.end
        };
        if total == 0 || self.start > total || end > total || end < self.start {
            return Err(ModelError::Validation(format!(
                "page range {}-{} is outside the {total}-page document",
                self.start,
                if self.end == u32::MAX {
                    total
                } else {
                    self.end
                },
            )));
        }
        Ok(((self.start - 1) as usize, end as usize))
    }

    fn invalid(input: &str) -> ModelError {
        ModelError::Validation(format!(
            "invalid page range {input:?}: expected N, N-M, N- or -M"
        ))
    }
}

/// Options controlling font and image embedding and conformance in the PDF
/// renderer.
///
/// The default options reproduce the standard-14 Type1 rendering with no
/// embedded fonts, no image support and no conformance claim.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenderOptions {
    /// Font name (the PPS font resource's `name`) → TrueType font file
    /// path, mirroring Ruby `RenderOptions` / `Renderer::Pdf` `font_paths:`.
    /// Fonts referenced by runs with codepoints are subset and embedded as
    /// Type0/CIDFontType2; missing or invalid files fall back to the
    /// standard-14 path.
    pub font_paths: BTreeMap<String, String>,
    /// Conformance profile claimed by the rendered document. Defaults to
    /// [`PdfConformance::None`] (no claim).
    pub conformance: PdfConformance,
    /// Document language tag (BCP 47, e.g. `zh-Hant`) used for
    /// language-localized glyph substitution (`GSUB` `locl`) when
    /// [`DocumentMetadata::lang`] is absent (for example on the
    /// single-page [`render_pdf_with_options`] path). Also emitted as the
    /// catalog `/Lang` when no document metadata language is given.
    pub lang: Option<String>,
    /// Render only this page range (1-based inclusive). Page-range rendering
    /// is applied by the pipeline renderer, which slices the lowered pages
    /// and renumbers the heading entries; `None` renders every page.
    pub page_range: Option<PageRange>,
}

/// Render a `PagePresentation` as a one-page PDF of `width` x `height`
/// points.
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when the page size is not a finite
/// positive number, and [`ModelError::Pdf`] when the eikogram serializer
/// fails.
pub fn render_pdf(page: &PagePresentation, width: f64, height: f64) -> Result<Vec<u8>> {
    Ok(render_pdf_with_report(page, width, height)?.bytes)
}

/// Render a `PagePresentation` as a one-page PDF, returning the bytes and
/// the renderer diagnostics (e.g. `ARO-RENDERER-002` for a font that could
/// not be embedded).
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when the page size is not a finite
/// positive number, and [`ModelError::Pdf`] when the eikogram serializer
/// fails.
pub fn render_pdf_with_report(
    page: &PagePresentation,
    width: f64,
    height: f64,
) -> Result<RenderReport> {
    render_pdf_with_options_and_report(page, width, height, &RenderOptions::default())
}

/// Render a `PagePresentation` as a one-page PDF with embedding options.
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when the page size is not a finite
/// positive number, and [`ModelError::Pdf`] when the eikogram serializer
/// fails.
pub fn render_pdf_with_options(
    page: &PagePresentation,
    width: f64,
    height: f64,
    options: &RenderOptions,
) -> Result<Vec<u8>> {
    Ok(render_pdf_with_options_and_report(page, width, height, options)?.bytes)
}

/// Render a `PagePresentation` as a one-page PDF with embedding options,
/// returning the bytes and the renderer diagnostics.
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when the page size is not a finite
/// positive number, and [`ModelError::Pdf`] when the eikogram serializer
/// fails.
pub fn render_pdf_with_options_and_report(
    page: &PagePresentation,
    width: f64,
    height: f64,
    options: &RenderOptions,
) -> Result<RenderReport> {
    render_document_with_options_and_report(
        &[PdfPage {
            presentation: page,
            width,
            height,
        }],
        None,
        &[],
        options,
    )
}

/// A base font name → PDF resource name ("F1", ...) registry shared by every
/// page of a document so the font dictionary is emitted once.
struct FontRegistry {
    index: BTreeMap<String, String>,
    /// (PDF resource name, base font name) in registration order.
    fonts: Vec<(String, String)>,
}

impl FontRegistry {
    fn new() -> Self {
        FontRegistry {
            index: BTreeMap::new(),
            fonts: Vec::new(),
        }
    }

    fn register(&mut self, base: &str) -> String {
        if let Some(resource) = self.index.get(base) {
            return resource.clone();
        }
        let resource = format!("F{}", self.fonts.len() + 1);
        self.index.insert(base.to_string(), resource.clone());
        self.fonts.push((resource.clone(), base.to_string()));
        resource
    }

    fn entries(&self) -> &[(String, String)] {
        &self.fonts
    }
}

/// One TrueType font that has been subset for the document's codepoints and
/// embedded as a Type0/CIDFontType2 Identity-H font.
struct EmbeddedFontRecord {
    embedder: Embedder,
    embedded: EmbeddedFont,
    /// PDF resource name ("EF1", ...), mirroring Ruby's `EF<n>` keys.
    resource: String,
}

/// Document-wide embedded fonts keyed by PPS font resource name, in
/// registration order.
struct EmbeddedFontSet {
    records: Vec<EmbeddedFontRecord>,
    by_name: BTreeMap<String, usize>,
    /// Font names from `font_paths` that failed to embed and fell back to a
    /// standard-14 substitute; already reported as `ARO-RENDERER-002`.
    failed: BTreeSet<String>,
}

impl EmbeddedFontSet {
    fn new() -> Self {
        EmbeddedFontSet {
            records: Vec::new(),
            by_name: BTreeMap::new(),
            failed: BTreeSet::new(),
        }
    }

    fn get(&self, name: &str) -> Option<&EmbeddedFontRecord> {
        let index = *self.by_name.get(name)?;
        self.records.get(index)
    }

    fn records(&self) -> &[EmbeddedFontRecord] {
        &self.records
    }

    fn has_failed(&self, name: &str) -> bool {
        self.failed.contains(name)
    }
}

/// Effective language for a glyph run: a non-empty `lang` in the run's
/// style extra overrides the document language.
fn effective_run_language<'a>(
    run: &'a GlyphRun,
    document_language: Option<&'a str>,
) -> Option<&'a str> {
    run.style
        .as_ref()
        .and_then(|style| style.extra.get("lang"))
        .and_then(|value| value.as_str())
        .filter(|language| !language.is_empty())
        .or(document_language)
}

/// Pre-scan every page's glyph runs, collecting codepoints per run font
/// name (the PPS font resource's `name`) and embedding each font present in
/// `font_paths` that has codepoints (Ruby
/// `Renderer::Pdf::FontEmbedding#prepare_embedded_fonts`). Missing or
/// unparsable fonts are reported as `ARO-RENDERER-002` diagnostics and the
/// standard-14 substitute path takes over.
fn prepare_embedded_fonts(
    pages: &[PdfPage<'_>],
    font_paths: &BTreeMap<String, String>,
    language: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> EmbeddedFontSet {
    let mut set = EmbeddedFontSet::new();
    if font_paths.is_empty() {
        return set;
    }
    let mut codepoints: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let mut seen: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut vertical_fonts: BTreeSet<String> = BTreeSet::new();
    let mut font_languages: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for page in pages {
        for op in &page.presentation.ops {
            let Op::GlyphText { run } = op else {
                continue;
            };
            let Some(text) = run.text.as_deref() else {
                continue;
            };
            let font_name = resolve_font_name(page.presentation, &run.font);
            if !font_paths.contains_key(&font_name) {
                continue;
            }
            if run.direction == TextDirection::Ttb && run.orientation == Orientation::Upright {
                vertical_fonts.insert(font_name.clone());
            }
            if let Some(run_language) = effective_run_language(run, language) {
                font_languages
                    .entry(font_name.clone())
                    .or_default()
                    .insert(run_language.to_string());
            }
            let entry = codepoints.entry(font_name.clone()).or_default();
            let seen_entry = seen.entry(font_name).or_default();
            for character in text.chars() {
                let codepoint = u32::from(character);
                if seen_entry.insert(codepoint) {
                    entry.push(codepoint);
                }
            }
        }
    }
    for (font_name, path) in font_paths {
        let Some(cps) = codepoints.get(font_name) else {
            continue;
        };
        if cps.is_empty() {
            continue;
        }
        let substitute = standard_base_font(font_name).to_string();
        let mut extra = serde_json::Map::new();
        extra.insert(
            "font".to_string(),
            serde_json::Value::String(font_name.clone()),
        );
        extra.insert(
            "substitute".to_string(),
            serde_json::Value::String(substitute.clone()),
        );
        if !Path::new(path).is_file() {
            extra.insert(
                "reason".to_string(),
                serde_json::Value::String("missing".to_string()),
            );
            push_renderer_diagnostic(
                diagnostics,
                None,
                "ARO-RENDERER-002",
                Severity::Warning,
                format!(
                    "font `{font_name}` could not be embedded from `{path}`: file not found; substitute `{substitute}` used"
                ),
                Some(path.clone()),
                extra,
            );
            set.failed.insert(font_name.clone());
            continue;
        }
        let mut embedder = match Embedder::new(path, Some(font_name)) {
            Ok(embedder) => embedder,
            Err(error) => {
                extra.insert(
                    "reason".to_string(),
                    serde_json::Value::String("parse".to_string()),
                );
                push_renderer_diagnostic(
                    diagnostics,
                    None,
                    "ARO-RENDERER-002",
                    Severity::Warning,
                    format!(
                        "font `{font_name}` could not be embedded from `{path}`: {error}; substitute `{substitute}` used"
                    ),
                    Some(path.clone()),
                    extra,
                );
                set.failed.insert(font_name.clone());
                continue;
            }
        };
        let embed_result = {
            let options = crate::font_embed::EmbedOptions {
                variations: &[],
                vertical: vertical_fonts.contains(font_name),
                language: None,
            };
            let languages: Vec<&str> = font_languages
                .get(font_name)
                .map(|set| set.iter().map(String::as_str).collect())
                .unwrap_or_default();
            embedder.embed_with_languages(cps, &options, &languages)
        };
        let embedded = match embed_result {
            Ok(embedded) => embedded,
            Err(error) => {
                extra.insert(
                    "reason".to_string(),
                    serde_json::Value::String("embed".to_string()),
                );
                push_renderer_diagnostic(
                    diagnostics,
                    None,
                    "ARO-RENDERER-002",
                    Severity::Warning,
                    format!(
                        "font `{font_name}` could not be embedded from `{path}`: {error}; substitute `{substitute}` used"
                    ),
                    Some(path.clone()),
                    extra,
                );
                set.failed.insert(font_name.clone());
                continue;
            }
        };
        let resource = format!("EF{}", set.records.len() + 1);
        let index = set.records.len();
        set.by_name.insert(font_name.clone(), index);
        set.records.push(EmbeddedFontRecord {
            embedder,
            embedded,
            resource,
        });
    }
    set
}

/// Report text runs that fall back to a non-embedded standard-14 font under
/// a conformance profile that requires embedded fonts (PDF/A-4, PDF/UA-2
/// and WTPDF). Fonts whose embedding already failed were reported by
/// [`prepare_embedded_fonts`] and are not reported twice.
fn report_unembedded_fonts(
    pages: &[PdfPage<'_>],
    embedded: &EmbeddedFontSet,
    conformance: PdfConformance,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(label) = conformance.label() else {
        return;
    };
    let mut reported: BTreeSet<String> = BTreeSet::new();
    for page in pages {
        for op in &page.presentation.ops {
            let Op::GlyphText { run } = op else {
                continue;
            };
            let Some(text) = run.text.as_deref() else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            let font_name = resolve_font_name(page.presentation, &run.font);
            if embedded.get(&font_name).is_some()
                || embedded.has_failed(&font_name)
                || !reported.insert(font_name.clone())
            {
                continue;
            }
            let substitute = standard_base_font(&font_name).to_string();
            let mut extra = serde_json::Map::new();
            extra.insert(
                "font".to_string(),
                serde_json::Value::String(font_name.clone()),
            );
            extra.insert(
                "substitute".to_string(),
                serde_json::Value::String(substitute.clone()),
            );
            extra.insert(
                "reason".to_string(),
                serde_json::Value::String("not_embedded".to_string()),
            );
            extra.insert(
                "conformance".to_string(),
                serde_json::Value::String(label.to_string()),
            );
            push_renderer_diagnostic(
                diagnostics,
                None,
                "ARO-RENDERER-002",
                Severity::Warning,
                format!(
                    "font `{font_name}` is not embedded (standard-14 substitute `{substitute}` used); {label} requires embedded fonts"
                ),
                None,
                extra,
            );
        }
    }
}

/// One raster image embedded as an XObject.
struct ImageXObject {
    resource: String,
    dict: Vec<(Value, Value)>,
    bytes: Vec<u8>,
}

/// Document-wide image XObject registry keyed by the PPS image reference.
struct ImageRegistry {
    by_ref: BTreeMap<String, String>,
    entries: Vec<ImageXObject>,
    /// Font blobs offered to the SVG rasterizer for `<text>` runs.
    svg_fonts: Arc<[Vec<u8>]>,
}

impl ImageRegistry {
    fn new(svg_fonts: Arc<[Vec<u8>]>) -> Self {
        ImageRegistry {
            by_ref: BTreeMap::new(),
            entries: Vec::new(),
            svg_fonts,
        }
    }

    fn register(&mut self, resource: &ImageResource, target_px: f64) -> Option<String> {
        if let Some(existing) = self.by_ref.get(&resource.image_ref) {
            return Some(existing.clone());
        }
        let loaded = load_image(resource, target_px, &self.svg_fonts)?;
        let name = format!("Im{}", self.entries.len() + 1);
        self.by_ref.insert(resource.image_ref.clone(), name.clone());
        self.entries.push(ImageXObject {
            resource: name.clone(),
            dict: loaded.dict,
            bytes: loaded.bytes,
        });
        Some(name)
    }

    fn entries(&self) -> &[ImageXObject] {
        &self.entries
    }
}

struct LoadedImage {
    dict: Vec<(Value, Value)>,
    bytes: Vec<u8>,
}

fn load_image(
    resource: &ImageResource,
    target_px: f64,
    svg_fonts: &Arc<[Vec<u8>]>,
) -> Option<LoadedImage> {
    if let Some((mime, bytes)) = crate::fo::decode_data_uri(&resource.image_ref) {
        let mime = mime.to_ascii_lowercase();
        if mime.contains("png") {
            return load_png_bytes(&bytes);
        }
        if mime.contains("jpeg") || mime.contains("jpg") {
            return load_jpeg_bytes(&bytes, resource);
        }
        if mime.contains("svg") {
            let png = rasterize_svg_bytes(&bytes, target_px, svg_fonts)?;
            return load_png_bytes(&png);
        }
        if mime.contains("gif") || mime.contains("webp") || mime.contains("bmp") {
            let metrics = claricle::image_metrics(&bytes).ok()?;
            let (png, _) = claricle::convert(&bytes, metrics.format, claricle::Format::Png).ok()?;
            return load_png_bytes(&png);
        }
        let metrics = claricle::image_metrics(&bytes).ok()?;
        if metrics.format == claricle::Format::Png {
            return load_png_bytes(&bytes);
        }
        if metrics.format.is_raster() {
            let (png, _) = claricle::convert(&bytes, metrics.format, claricle::Format::Png).ok()?;
            return load_png_bytes(&png);
        }
        return None;
    }
    match resource.format {
        ImageFormat::Png => {
            let bytes = std::fs::read(&resource.image_ref).ok()?;
            if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                return load_png_bytes(&bytes);
            }
            let metrics = claricle::image_metrics(&bytes).ok()?;
            if metrics.format == claricle::Format::Png {
                return load_png_bytes(&bytes);
            }
            if metrics.format.is_raster() {
                let (png, _) =
                    claricle::convert(&bytes, metrics.format, claricle::Format::Png).ok()?;
                return load_png_bytes(&png);
            }
            None
        }
        ImageFormat::Jpeg => load_jpeg_image(resource),
        ImageFormat::Svg => {
            let bytes = std::fs::read(&resource.image_ref).ok()?;
            let png = rasterize_svg_bytes(&bytes, target_px, svg_fonts)?;
            load_png_bytes(&png)
        }
        ImageFormat::Jpeg2000 => None,
    }
}

/// Rasterizes SVG bytes to PNG bytes through claricle at roughly the
/// target display resolution (clamped so tiny thumbnails stay legible and
/// full-page figures do not allocate unbounded bitmaps).
fn rasterize_svg_bytes(svg: &[u8], target_px: f64, fonts: &Arc<[Vec<u8>]>) -> Option<Vec<u8>> {
    let intrinsic_width = claricle::image_metrics(svg)
        .ok()
        .map(|metrics| f64::from(metrics.width))
        .filter(|width| *width > 0.0);
    let scale = intrinsic_width
        .map(|width| (target_px / width).clamp(0.25, 4.0))
        .unwrap_or(1.0);
    let options = claricle::SvgRasterOptions {
        scale,
        background: Some([255, 255, 255, 255]),
        fonts: fonts.clone(),
    };
    claricle::rasterize_svg(svg, &options)
        .ok()
        .map(|(png, _loss)| png)
}

fn load_jpeg_image(resource: &ImageResource) -> Option<LoadedImage> {
    let bytes = std::fs::read(&resource.image_ref).ok()?;
    load_jpeg_bytes(&bytes, resource)
}

fn load_jpeg_bytes(bytes: &[u8], resource: &ImageResource) -> Option<LoadedImage> {
    let info = parse_jpeg_info(bytes);
    let width = info
        .as_ref()
        .map_or(resource.width, |info| Some(info.width))?;
    let height = info
        .as_ref()
        .map_or(resource.height, |info| Some(info.height))?;
    if width == 0 || height == 0 {
        return None;
    }
    let color_space = match info.as_ref().map(|info| info.components) {
        Some(1) => "DeviceGray",
        Some(4) => "DeviceCMYK",
        _ => "DeviceRGB",
    };
    Some(LoadedImage {
        dict: image_dict(width, height, color_space, "DCTDecode"),
        bytes: bytes.to_vec(),
    })
}

fn load_png_bytes(bytes: &[u8]) -> Option<LoadedImage> {
    let (width, height, color_space, pixels) = decode_png(bytes)?;
    if width == 0 || height == 0 {
        return None;
    }
    let compressed = deflate(&pixels)?;
    Some(LoadedImage {
        dict: image_dict(width, height, color_space, "FlateDecode"),
        bytes: compressed,
    })
}

fn decode_png(bytes: &[u8]) -> Option<(u32, u32, &'static str, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    let pixels = &buffer[..info.buffer_size()];
    let width = info.width;
    let height = info.height;
    let pixel_count = width as usize * height as usize;
    match info.color_type {
        png::ColorType::Grayscale => Some((width, height, "DeviceGray", pixels.to_vec())),
        png::ColorType::GrayscaleAlpha => {
            let mut gray = Vec::with_capacity(pixel_count);
            for chunk in pixels.as_chunks::<2>().0 {
                gray.push(chunk[0]);
            }
            Some((width, height, "DeviceGray", gray))
        }
        png::ColorType::Rgb => Some((width, height, "DeviceRGB", pixels.to_vec())),
        png::ColorType::Rgba => {
            let mut rgb = Vec::with_capacity(pixel_count * 3);
            for chunk in pixels.as_chunks::<4>().0 {
                rgb.extend_from_slice(&chunk[..3]);
            }
            Some((width, height, "DeviceRGB", rgb))
        }
        png::ColorType::Indexed => None,
    }
}

fn deflate(bytes: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).ok()?;
    encoder.finish().ok()
}

fn image_dict(width: u32, height: u32, color_space: &str, filter: &str) -> Vec<(Value, Value)> {
    vec![
        (pdf_name("Type"), pdf_name("XObject")),
        (pdf_name("Subtype"), pdf_name("Image")),
        (pdf_name("Width"), Value::Integer(i64::from(width))),
        (pdf_name("Height"), Value::Integer(i64::from(height))),
        (pdf_name("ColorSpace"), pdf_name(color_space)),
        (pdf_name("BitsPerComponent"), Value::Integer(8)),
        (pdf_name("Filter"), pdf_name(filter)),
    ]
}

struct JpegInfo {
    width: u32,
    height: u32,
    components: u8,
}

/// Reads the frame dimensions from a JPEG's `SOF` marker.
fn parse_jpeg_info(bytes: &[u8]) -> Option<JpegInfo> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut offset = 2usize;
    while offset < bytes.len() {
        while offset < bytes.len() && bytes[offset] != 0xFF {
            offset += 1;
        }
        while offset < bytes.len() && bytes[offset] == 0xFF {
            offset += 1;
        }
        if offset >= bytes.len() {
            return None;
        }
        let marker = bytes[offset];
        offset += 1;
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if offset + 2 > bytes.len() {
            return None;
        }
        let length = usize::from(u16::from_be_bytes([bytes[offset], bytes[offset + 1]]));
        if length < 2 || offset + length > bytes.len() {
            return None;
        }
        let is_sof = matches!(
            marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
        );
        if is_sof {
            if length < 8 {
                return None;
            }
            let height = u16::from_be_bytes([bytes[offset + 3], bytes[offset + 4]]);
            let width = u16::from_be_bytes([bytes[offset + 5], bytes[offset + 6]]);
            let components = bytes[offset + 7];
            return Some(JpegInfo {
                width: u32::from(width),
                height: u32::from(height),
                components,
            });
        }
        offset += length;
    }
    None
}

/// One text line extracted from an SVG `<text>`/`<tspan>` element.
struct SvgTextItem {
    text: String,
    x: f64,
    y: f64,
    font_size: f64,
    bold: bool,
    italic: bool,
}

struct SvgTextLayer {
    view_box: (f64, f64, f64, f64),
    items: Vec<SvgTextItem>,
}

#[derive(Debug, Clone)]
struct SvgNode {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<SvgChild>,
}

#[derive(Debug, Clone)]
enum SvgChild {
    Element(SvgNode),
    Text(String),
}

impl SvgNode {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Parses the text positions and styles of an SVG document into a text
/// layer. Uses the same lightweight SAX parser as the FO front end.
fn svg_text_layer(svg: &str) -> SvgTextLayer {
    let Some(root) = parse_svg_tree(svg) else {
        return SvgTextLayer {
            view_box: (0.0, 0.0, 1.0, 1.0),
            items: Vec::new(),
        };
    };
    let view_box = root
        .attr("viewBox")
        .map(parse_svg_numbers)
        .filter(|numbers| numbers.len() >= 4)
        .map(|numbers| (numbers[0], numbers[1], numbers[2], numbers[3]))
        .unwrap_or((0.0, 0.0, 1.0, 1.0));
    let mut css = String::new();
    collect_svg_style_text(&root, &mut css);
    let styles = parse_svg_class_styles(&css);
    let mut items = Vec::new();
    collect_svg_text_items(&root, &styles, &mut items);
    SvgTextLayer { view_box, items }
}

fn parse_svg_tree(svg: &str) -> Option<SvgNode> {
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Builder {
        stack: Vec<SvgNode>,
        root: Option<SvgNode>,
    }

    let builder = Rc::new(RefCell::new(Builder::default()));
    let mut handler = leptris::sax::Handler::default();
    {
        let builder = Rc::clone(&builder);
        handler.start_element = Some(Box::new(move |qname, attributes| {
            let name = qname.rsplit(':').next().unwrap_or(qname).to_string();
            builder.borrow_mut().stack.push(SvgNode {
                name,
                attributes: attributes.to_vec(),
                children: Vec::new(),
            });
        }));
    }
    {
        let builder = Rc::clone(&builder);
        handler.end_element = Some(Box::new(move |_| {
            let mut builder = builder.borrow_mut();
            if let Some(node) = builder.stack.pop() {
                if let Some(parent) = builder.stack.last_mut() {
                    parent.children.push(SvgChild::Element(node));
                } else {
                    builder.root = Some(node);
                }
            }
        }));
    }
    {
        let builder = Rc::clone(&builder);
        handler.characters = Some(Box::new(move |text| {
            let mut builder = builder.borrow_mut();
            if let Some(parent) = builder.stack.last_mut() {
                if let Some(SvgChild::Text(existing)) = parent.children.last_mut() {
                    existing.push_str(text);
                } else {
                    parent.children.push(SvgChild::Text(text.to_string()));
                }
            }
        }));
    }
    {
        let builder = Rc::clone(&builder);
        handler.cdata = Some(Box::new(move |text| {
            let mut builder = builder.borrow_mut();
            if let Some(parent) = builder.stack.last_mut() {
                if let Some(SvgChild::Text(existing)) = parent.children.last_mut() {
                    existing.push_str(text);
                } else {
                    parent.children.push(SvgChild::Text(text.to_string()));
                }
            }
        }));
    }
    leptris::sax::parse(svg.as_bytes(), &mut handler).ok()?;
    let root = builder.borrow_mut().root.take();
    root
}

fn collect_svg_style_text(node: &SvgNode, out: &mut String) {
    if node.name == "style" {
        collect_svg_node_text(node, out);
        return;
    }
    for child in &node.children {
        if let SvgChild::Element(element) = child {
            collect_svg_style_text(element, out);
        }
    }
}

fn collect_svg_node_text(node: &SvgNode, out: &mut String) {
    for child in &node.children {
        match child {
            SvgChild::Text(text) => out.push_str(text),
            SvgChild::Element(element) => collect_svg_node_text(element, out),
        }
    }
}

#[derive(Default, Clone, Copy)]
struct SvgClassStyle {
    font_size: Option<f64>,
    bold: bool,
    italic: bool,
}

fn parse_svg_class_styles(css: &str) -> BTreeMap<String, SvgClassStyle> {
    let mut styles: BTreeMap<String, SvgClassStyle> = BTreeMap::new();
    for rule in css.split('}') {
        let Some((selectors, declarations)) = rule.split_once('{') else {
            continue;
        };
        let mut style = SvgClassStyle::default();
        for declaration in declarations.split(';') {
            let Some((property, value)) = declaration.split_once(':') else {
                continue;
            };
            let property = property.trim();
            let value = value.trim();
            match property {
                "font-size" => {
                    let number: String = value
                        .chars()
                        .take_while(|character| {
                            character.is_ascii_digit() || *character == '.' || *character == '-'
                        })
                        .collect();
                    if let Ok(parsed) = number.parse::<f64>() {
                        if parsed.is_finite() && parsed > 0.0 {
                            style.font_size = Some(parsed);
                        }
                    }
                }
                "font-style" => style.italic = value == "italic" || value == "oblique",
                "font-weight" => {
                    style.bold = value == "bold" || value == "bolder" || {
                        value.parse::<u32>().is_ok_and(|weight| weight >= 600)
                    };
                }
                _ => {}
            }
        }
        for selector in selectors.split(',') {
            let selector = selector.trim();
            if let Some(class) = selector.strip_prefix('.') {
                styles.insert(class.to_string(), style);
            }
        }
    }
    styles
}

fn collect_svg_text_items(
    node: &SvgNode,
    styles: &BTreeMap<String, SvgClassStyle>,
    out: &mut Vec<SvgTextItem>,
) {
    if node.name == "text" {
        emit_svg_text_element(node, styles, out);
        return;
    }
    if matches!(node.name.as_str(), "style" | "defs" | "title" | "desc") {
        return;
    }
    for child in &node.children {
        if let SvgChild::Element(element) = child {
            collect_svg_text_items(element, styles, out);
        }
    }
}

fn emit_svg_text_element(
    node: &SvgNode,
    styles: &BTreeMap<String, SvgClassStyle>,
    out: &mut Vec<SvgTextItem>,
) {
    let style = node
        .attr("class")
        .and_then(|class| styles.get(class))
        .copied()
        .unwrap_or_default();
    let font_size = style.font_size.unwrap_or(10.0);
    let (base_x, base_y) = node
        .attr("transform")
        .map(parse_svg_translate)
        .unwrap_or((0.0, 0.0));
    let mut emitted_tspan = false;
    for child in &node.children {
        let SvgChild::Element(span) = child else {
            continue;
        };
        if span.name != "tspan" {
            continue;
        }
        emitted_tspan = true;
        let x = span
            .attr("x")
            .and_then(parse_svg_first_number)
            .unwrap_or(0.0);
        let y = span
            .attr("y")
            .and_then(parse_svg_first_number)
            .unwrap_or(0.0);
        let mut text = String::new();
        collect_svg_node_text(span, &mut text);
        let normalized = normalize_svg_text(&text);
        if !normalized.is_empty() {
            out.push(SvgTextItem {
                text: normalized,
                x: base_x + x,
                y: base_y + y,
                font_size,
                bold: style.bold,
                italic: style.italic,
            });
        }
    }
    if emitted_tspan {
        return;
    }
    let x = node
        .attr("x")
        .and_then(parse_svg_first_number)
        .unwrap_or(0.0);
    let y = node
        .attr("y")
        .and_then(parse_svg_first_number)
        .unwrap_or(0.0);
    let mut text = String::new();
    for child in &node.children {
        if let SvgChild::Text(value) = child {
            text.push_str(value);
        }
    }
    let normalized = normalize_svg_text(&text);
    if !normalized.is_empty() {
        out.push(SvgTextItem {
            text: normalized,
            x: base_x + x,
            y: base_y + y,
            font_size,
            bold: style.bold,
            italic: style.italic,
        });
    }
}

fn normalize_svg_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_svg_numbers(text: &str) -> Vec<f64> {
    text.split(|character: char| {
        !(character.is_ascii_digit() || character == '.' || character == '-' || character == '+')
    })
    .filter(|part| !part.is_empty())
    .filter_map(|part| part.parse::<f64>().ok())
    .filter(|value| value.is_finite())
    .collect()
}

fn parse_svg_first_number(text: &str) -> Option<f64> {
    parse_svg_numbers(text).into_iter().next()
}

fn parse_svg_translate(transform: &str) -> (f64, f64) {
    let start = transform.find("translate(");
    if let Some(start) = start {
        let rest = &transform[start + "translate(".len()..];
        let end = rest.find(')').unwrap_or(rest.len());
        let numbers = parse_svg_numbers(&rest[..end]);
        if let Some(x) = numbers.first() {
            return (*x, numbers.get(1).copied().unwrap_or(0.0));
        }
    }
    (0.0, 0.0)
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

fn pdf_name(text: &str) -> Value {
    Value::name(text.as_bytes().to_vec())
}

enum LinkTarget {
    Uri(Vec<u8>),
    /// 1-based destination page number for a GoTo link.
    Destination {
        page: u32,
    },
}

struct LinkAnnotation {
    rect: [f64; 4],
    target: LinkTarget,
    /// MCID of the enclosing marked-content sequence, used to attach the
    /// annotation to its structure element through an `OBJR` dictionary.
    enclosing_mcid: Option<u32>,
}

/// One optional content group (OCG) registered from a `BeginLayer` op, in
/// document order of first appearance.
struct LayerEntry {
    /// PDF resource name (`MC1`, …) used in `/OC /MCn BDC` and the page
    /// `/Properties` dictionary.
    resource: String,
    /// Resolved display name emitted as the OCG `/Name`.
    name: String,
    /// Whether the OCG belongs in `/ON` (true) or `/OFF` (false).
    default_visible: bool,
}

/// Layer id → PDF resource name registry shared by every page of a document
/// so each distinct layer becomes one OCG object in first-appearance order.
struct LayerRegistry {
    index: BTreeMap<String, String>,
    layers: Vec<LayerEntry>,
}

impl LayerRegistry {
    fn new() -> Self {
        LayerRegistry {
            index: BTreeMap::new(),
            layers: Vec::new(),
        }
    }

    fn register(
        &mut self,
        layer: &str,
        op_name: Option<&str>,
        resources: &crate::pps::Resources,
    ) -> String {
        if let Some(resource) = self.index.get(layer) {
            return resource.clone();
        }
        let resource = format!("MC{}", self.layers.len() + 1);
        let declared = resources
            .layers
            .as_ref()
            .and_then(|layers| layers.get(layer));
        let name = crate::pps::layer_display_name(resources, layer, op_name);
        let default_visible = declared
            .and_then(|layer_resource| layer_resource.default_visible)
            .unwrap_or(true);
        self.index.insert(layer.to_string(), resource.clone());
        self.layers.push(LayerEntry {
            resource: resource.clone(),
            name,
            default_visible,
        });
        resource
    }

    fn entries(&self) -> &[LayerEntry] {
        &self.layers
    }
}

/// Shared per-document registries threaded through every page render.
struct RenderRegistries {
    fonts: FontRegistry,
    images: ImageRegistry,
    layers: LayerRegistry,
}

impl RenderRegistries {
    fn new(svg_fonts: Arc<[Vec<u8>]>) -> Self {
        RenderRegistries {
            fonts: FontRegistry::new(),
            images: ImageRegistry::new(svg_fonts),
            layers: LayerRegistry::new(),
        }
    }
}

/// The rendered content stream and annotations of one page.
struct RenderedPage {
    width: f64,
    height: f64,
    content: Vec<u8>,
    annotations: Vec<LinkAnnotation>,
    /// XObject resource names referenced by this page's content stream.
    xobjects: BTreeSet<String>,
    /// Layer resource names (`MC1`, …) referenced by this page's content.
    layers: BTreeSet<String>,
}

struct PaintSpec {
    fill: Option<[u8; 3]>,
    stroke: Option<[u8; 3]>,
    stroke_width: f64,
}

/// A run's text-space frame mapped into PDF user space: local `+x`
/// advances along the text direction and local `+y` is the glyph-up
/// direction. `(a, b, c, d)` is [`text_matrix_frame`]; `(origin_x,
/// origin_y)` is the baseline converted through `pdf_point`.
#[derive(Debug, Clone, Copy)]
struct DecorationFrame {
    origin_x: f64,
    origin_y: f64,
    a: f64,
    b: f64,
    c: f64,
    d: f64,
}

impl DecorationFrame {
    /// Maps a local text-space point `(x, y)` to PDF user space.
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.origin_x + self.a * x + self.c * y,
            self.origin_y + self.b * x + self.d * y,
        )
    }
}

/// Appends one filled circle of `radius` centred at `(cx, cy)` to `block`:
/// a move-to followed by four cubic Béziers using the standard
/// `0.5522847498` control-point factor, closed and filled.
fn push_emphasis_circle(block: &mut String, cx: f64, cy: f64, radius: f64, kappa: f64) {
    block.push_str(&format!(
        "{} {} m\n\
         {} {} {} {} {} {} c\n\
         {} {} {} {} {} {} c\n\
         {} {} {} {} {} {} c\n\
         {} {} {} {} {} {} c\nh\nf\n",
        fmt_number(cx + radius),
        fmt_number(cy),
        fmt_number(cx + radius),
        fmt_number(cy - kappa),
        fmt_number(cx + kappa),
        fmt_number(cy - radius),
        fmt_number(cx),
        fmt_number(cy - radius),
        fmt_number(cx - kappa),
        fmt_number(cy - radius),
        fmt_number(cx - radius),
        fmt_number(cy - kappa),
        fmt_number(cx - radius),
        fmt_number(cy),
        fmt_number(cx - radius),
        fmt_number(cy + kappa),
        fmt_number(cx - kappa),
        fmt_number(cy + radius),
        fmt_number(cx),
        fmt_number(cy + radius),
        fmt_number(cx + kappa),
        fmt_number(cy + radius),
        fmt_number(cx + radius),
        fmt_number(cy + kappa),
        fmt_number(cx + radius),
        fmt_number(cy),
    ));
}

struct Renderer<'a> {
    page: &'a PagePresentation,
    height: f64,
    content: Vec<u8>,
    fonts: &'a mut FontRegistry,
    images: &'a mut ImageRegistry,
    layers: &'a mut LayerRegistry,
    embedded: &'a EmbeddedFontSet,
    language: Option<&'a str>,
    annotations: Vec<LinkAnnotation>,
    xobjects: BTreeSet<String>,
    page_layers: BTreeSet<String>,
    diagnostics: &'a mut Vec<Diagnostic>,
    reported_images: BTreeSet<String>,
    /// Stack of MCIDs for currently open marked-content sequences.
    marked_stack: Vec<u32>,
}

impl<'a> Renderer<'a> {
    fn new(
        page: &'a PagePresentation,
        height: f64,
        fonts: &'a mut FontRegistry,
        images: &'a mut ImageRegistry,
        layers: &'a mut LayerRegistry,
        embedded: &'a EmbeddedFontSet,
        diagnostics: &'a mut Vec<Diagnostic>,
    ) -> Self {
        Renderer {
            page,
            height,
            content: Vec::new(),
            fonts,
            images,
            layers,
            embedded,
            language: None,
            annotations: Vec::new(),
            xobjects: BTreeSet::new(),
            page_layers: BTreeSet::new(),
            diagnostics,
            reported_images: BTreeSet::new(),
            marked_stack: Vec::new(),
        }
    }

    fn report(
        &mut self,
        code: &str,
        message: String,
        extra: serde_json::Map<String, serde_json::Value>,
    ) {
        let page = self.page.page.number;
        push_renderer_diagnostic(
            self.diagnostics,
            Some(page),
            code,
            Severity::Warning,
            message,
            None,
            extra,
        );
    }

    fn render(&mut self) {
        let mut open_marked = 0usize;
        let mut open_layers = 0usize;
        for op in &self.page.ops {
            match op {
                Op::Draw { body } => self.draw(body),
                Op::GlyphText { run } => self.glyph_text(run),
                Op::BeginMarkedContent { tag, mcid, .. } => {
                    let name = sanitize_name(tag);
                    self.content
                        .extend(format!("/{name} << /MCID {mcid} >> BDC\n").as_bytes());
                    self.marked_stack.push(*mcid);
                    open_marked += 1;
                }
                Op::EndMarkedContent => {
                    if open_marked > 0 {
                        self.content.extend_from_slice(b"EMC\n");
                        self.marked_stack.pop();
                        open_marked -= 1;
                    }
                }
                Op::BeginAnnotation {
                    kind, rect, target, ..
                } => self.begin_annotation(*kind, *rect, target),
                Op::EndAnnotation { .. } => {}
                Op::BeginLayer { layer, name } => {
                    let resource =
                        self.layers
                            .register(layer, name.as_deref(), &self.page.resources);
                    self.page_layers.insert(resource.clone());
                    self.content
                        .extend(format!("/OC /{resource} BDC\n").as_bytes());
                    open_layers += 1;
                }
                Op::EndLayer { .. } => {
                    if open_layers > 0 {
                        self.content.extend_from_slice(b"EMC\n");
                        open_layers -= 1;
                    }
                }
            }
        }
        for _ in 0..open_marked {
            self.content.extend_from_slice(b"EMC\n");
        }
        for _ in 0..open_layers {
            self.content.extend_from_slice(b"EMC\n");
        }
    }

    fn pdf_point(&self, x: f64, y: f64) -> (f64, f64) {
        (x, self.height - y)
    }

    fn draw(&mut self, body: &DrawBody) {
        match body {
            DrawBody::Shape(shape) => self.draw_shape(shape),
            DrawBody::Path(path) => self.draw_path(path),
            DrawBody::Image(image) => self.draw_image(image),
        }
    }

    fn draw_image(&mut self, draw: &ImageDraw) {
        let Some(resource) = self
            .page
            .resources
            .images
            .as_ref()
            .and_then(|images| images.get(&draw.image))
        else {
            let mut extra = serde_json::Map::new();
            extra.insert(
                "image".to_string(),
                serde_json::Value::String(draw.image.clone()),
            );
            self.report(
                "ARO-RENDERER-003",
                format!("image resource `{}` not found; draw skipped", draw.image),
                extra,
            );
            return;
        };
        let rect = normalize_rect(draw.rect);
        if !rect.width.is_finite()
            || !rect.height.is_finite()
            || rect.width <= 0.0
            || rect.height <= 0.0
        {
            let mut extra = serde_json::Map::new();
            extra.insert(
                "image".to_string(),
                serde_json::Value::String(resource.image_ref.clone()),
            );
            extra.insert(
                "reason".to_string(),
                serde_json::Value::String("invalid_geometry".to_string()),
            );
            self.report(
                "ARO-RENDERER-003",
                format!(
                    "image `{}` has invalid draw geometry; draw skipped",
                    resource.image_ref
                ),
                extra,
            );
            return;
        }
        let target_px = (rect.width * 96.0 / 72.0).max(1.0);
        let Some(name) = self.images.register(resource, target_px) else {
            if self.reported_images.insert(resource.image_ref.clone()) {
                let reason = match resource.format {
                    ImageFormat::Jpeg2000 => "JPEG2000 images are not supported",
                    ImageFormat::Svg => "SVG could not be rasterized",
                    _ => "image could not be loaded or decoded",
                };
                let mut extra = serde_json::Map::new();
                extra.insert(
                    "image".to_string(),
                    serde_json::Value::String(resource.image_ref.clone()),
                );
                extra.insert(
                    "reason".to_string(),
                    serde_json::Value::String(reason.to_string()),
                );
                self.report(
                    "ARO-RENDERER-003",
                    format!(
                        "image `{}` could not be embedded: {reason}; draw skipped",
                        resource.image_ref
                    ),
                    extra,
                );
            }
            return;
        };
        let x = rect.x;
        let y = self.height - (rect.y + rect.height);
        self.xobjects.insert(name.clone());
        self.content.extend(
            format!(
                "q\n{} 0 0 {} {} {} cm\n/{} Do\nQ\n",
                fmt_number(rect.width),
                fmt_number(rect.height),
                fmt_number(x),
                fmt_number(y),
                name
            )
            .as_bytes(),
        );
        if resource.format == ImageFormat::Svg {
            self.draw_svg_text_layer(resource, rect);
        }
    }

    /// Emits the SVG's `<text>` elements as an invisible (render mode 3)
    /// text layer over the rasterized figure so figure labels remain
    /// searchable and extractable, positioned from the SVG coordinates
    /// mapped into the image rectangle.
    fn draw_svg_text_layer(&mut self, resource: &ImageResource, rect: crate::common::Rect) {
        let svg = if let Some((mime, bytes)) = crate::fo::decode_data_uri(&resource.image_ref) {
            if !mime.to_ascii_lowercase().contains("svg") {
                return;
            }
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            let Ok(svg) = std::fs::read_to_string(&resource.image_ref) else {
                return;
            };
            svg
        };
        let layer = svg_text_layer(&svg);
        if layer.items.is_empty() {
            return;
        }
        let width = layer.view_box.2.max(1e-6);
        let height = layer.view_box.3.max(1e-6);
        let scale_x = rect.width / width;
        let scale_y = rect.height / height;
        for item in &layer.items {
            let base = match (item.bold, item.italic) {
                (true, true) => "Helvetica-BoldOblique",
                (true, false) => "Helvetica-Bold",
                (false, true) => "Helvetica-Oblique",
                (false, false) => "Helvetica",
            };
            let font = self.fonts.register(base);
            let page_x = rect.x + (item.x - layer.view_box.0) * scale_x;
            let page_y = rect.y + (item.y - layer.view_box.1) * scale_y;
            let pdf_x = page_x;
            let pdf_y = self.height - page_y;
            let size = (item.font_size * scale_y).max(0.5);
            self.content.extend_from_slice(b"q\nBT\n3 Tr\n");
            self.content
                .extend(format!("/{font} {} Tf\n", fmt_number(size)).as_bytes());
            self.content.extend(
                format!("1 0 0 1 {} {} Tm\n", fmt_number(pdf_x), fmt_number(pdf_y)).as_bytes(),
            );
            push_text(&mut self.content, &item.text);
            self.content.extend_from_slice(b" Tj\nET\nQ\n");
        }
    }

    fn draw_shape(&mut self, shape: &ShapeDraw) {
        let style = shape.style.as_ref();
        match shape.shape {
            ShapeKind::Line => {
                let rect = shape.rect;
                let (x0, y0) = self.pdf_point(rect.x, rect.y);
                let (x1, y1) = self.pdf_point(rect.x + rect.width, rect.y + rect.height);
                self.content.extend(
                    format!(
                        "{} {} m {} {} l\n",
                        fmt_number(x0),
                        fmt_number(y0),
                        fmt_number(x1),
                        fmt_number(y1)
                    )
                    .as_bytes(),
                );
                let op = self.emit_paint(style, true);
                self.content.extend(format!("{op}\n").as_bytes());
            }
            ShapeKind::Rect => {
                let rect = normalize_rect(shape.rect);
                let (px, py) = self.pdf_point(rect.x, rect.y + rect.height);
                self.content.extend(
                    format!(
                        "{} {} {} {} re\n",
                        fmt_number(px),
                        fmt_number(py),
                        fmt_number(rect.width),
                        fmt_number(rect.height)
                    )
                    .as_bytes(),
                );
                let op = self.emit_paint(style, false);
                self.content.extend(format!("{op}\n").as_bytes());
            }
            ShapeKind::Ellipse => {
                let rect = shape.rect;
                let cx = rect.x + rect.width / 2.0;
                let cy = rect.y + rect.height / 2.0;
                let rx = (rect.width / 2.0).abs();
                let ry = (rect.height / 2.0).abs();
                self.ellipse_path(cx, cy, rx, ry);
                let op = self.emit_paint(style, false);
                self.content.extend(format!("{op}\n").as_bytes());
            }
            ShapeKind::Polygon => {
                let rect = normalize_rect(shape.rect);
                let corners = [
                    (rect.x, rect.y),
                    (rect.x + rect.width, rect.y),
                    (rect.x + rect.width, rect.y + rect.height),
                    (rect.x, rect.y + rect.height),
                ];
                for (index, (x, y)) in corners.iter().enumerate() {
                    let (px, py) = self.pdf_point(*x, *y);
                    let operator = if index == 0 { "m" } else { "l" };
                    self.content.extend(
                        format!("{} {} {operator}\n", fmt_number(px), fmt_number(py)).as_bytes(),
                    );
                }
                self.content.extend_from_slice(b"h\n");
                let op = self.emit_paint(style, false);
                self.content.extend(format!("{op}\n").as_bytes());
            }
        }
    }

    fn ellipse_path(&mut self, cx: f64, cy: f64, rx: f64, ry: f64) {
        let k = 0.552_284_749_830_793_6;
        let (start_x, start_y) = self.pdf_point(cx + rx, cy);
        self.content
            .extend(format!("{} {} m\n", fmt_number(start_x), fmt_number(start_y)).as_bytes());
        let curves = [
            [
                (cx + rx, cy + k * ry),
                (cx + k * rx, cy + ry),
                (cx, cy + ry),
            ],
            [
                (cx - k * rx, cy + ry),
                (cx - rx, cy + k * ry),
                (cx - rx, cy),
            ],
            [
                (cx - rx, cy - k * ry),
                (cx - k * rx, cy - ry),
                (cx, cy - ry),
            ],
            [
                (cx + k * rx, cy - ry),
                (cx + rx, cy - k * ry),
                (cx + rx, cy),
            ],
        ];
        for curve in curves {
            let mut values = Vec::with_capacity(6);
            for (x, y) in curve {
                let (px, py) = self.pdf_point(x, y);
                values.push(fmt_number(px));
                values.push(fmt_number(py));
            }
            self.content
                .extend(format!("{} c\n", values.join(" ")).as_bytes());
        }
        self.content.extend_from_slice(b"h\n");
    }

    fn draw_path(&mut self, path: &PathDraw) {
        if path.path.is_empty() {
            return;
        }
        let mut current: Option<[f64; 2]> = None;
        for command in &path.path {
            let points = command.points.as_deref().unwrap_or(&[]);
            match command.op {
                PathOp::M => {
                    if let Some(point) = points.first() {
                        let (x, y) = self.pdf_point(point[0], point[1]);
                        self.content
                            .extend(format!("{} {} m\n", fmt_number(x), fmt_number(y)).as_bytes());
                        current = Some(*point);
                    }
                }
                PathOp::L => {
                    if let Some(point) = points.first() {
                        let (x, y) = self.pdf_point(point[0], point[1]);
                        self.content
                            .extend(format!("{} {} l\n", fmt_number(x), fmt_number(y)).as_bytes());
                        current = Some(*point);
                    }
                }
                PathOp::C => {
                    if points.len() >= 3 {
                        let mut values = Vec::with_capacity(6);
                        for point in &points[..3] {
                            let (x, y) = self.pdf_point(point[0], point[1]);
                            values.push(fmt_number(x));
                            values.push(fmt_number(y));
                        }
                        self.content
                            .extend(format!("{} c\n", values.join(" ")).as_bytes());
                        current = Some(points[2]);
                    }
                }
                PathOp::Q => {
                    if points.len() >= 2 {
                        let control = points[0];
                        let end = points[1];
                        let start = current.unwrap_or(control);
                        let first = [
                            start[0] + 2.0 / 3.0 * (control[0] - start[0]),
                            start[1] + 2.0 / 3.0 * (control[1] - start[1]),
                        ];
                        let second = [
                            end[0] + 2.0 / 3.0 * (control[0] - end[0]),
                            end[1] + 2.0 / 3.0 * (control[1] - end[1]),
                        ];
                        let mut values = Vec::with_capacity(6);
                        for point in [first, second, end] {
                            let (x, y) = self.pdf_point(point[0], point[1]);
                            values.push(fmt_number(x));
                            values.push(fmt_number(y));
                        }
                        self.content
                            .extend(format!("{} c\n", values.join(" ")).as_bytes());
                        current = Some(end);
                    }
                }
                PathOp::Z => self.content.extend_from_slice(b"h\n"),
            }
        }
        let op = self.emit_paint(path.style.as_ref(), false);
        self.content.extend(format!("{op}\n").as_bytes());
    }

    fn resolve_paint(&self, style: Option<&Style>, line: bool) -> PaintSpec {
        let fill_attr = fill_attr(style);
        let stroke_attr = style.and_then(|style| {
            style
                .extra
                .get("stroke_color")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        });
        let stroke_width = style
            .and_then(|style| {
                style
                    .extra
                    .get("stroke_width")
                    .and_then(|value| value.as_f64())
            })
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(1.0);
        let fill_color = fill_attr
            .as_deref()
            .and_then(|text| self.resolve_colour(text));
        let stroke_color = stroke_attr
            .as_deref()
            .and_then(|text| self.resolve_colour(text));
        if line {
            PaintSpec {
                fill: None,
                stroke: Some(stroke_color.or(fill_color).unwrap_or([0, 0, 0])),
                stroke_width,
            }
        } else if fill_color.is_none() && stroke_color.is_none() {
            PaintSpec {
                fill: Some([0, 0, 0]),
                stroke: None,
                stroke_width,
            }
        } else {
            PaintSpec {
                fill: fill_color,
                stroke: stroke_color,
                stroke_width,
            }
        }
    }

    fn emit_paint(&mut self, style: Option<&Style>, line: bool) -> &'static str {
        let paint = self.resolve_paint(style, line);
        if let Some(color) = paint.fill {
            self.content.extend(
                format!(
                    "{} {} {} rg\n",
                    unit(color[0]),
                    unit(color[1]),
                    unit(color[2])
                )
                .as_bytes(),
            );
        }
        if let Some(color) = paint.stroke {
            self.content.extend(
                format!(
                    "{} {} {} RG\n{} w\n",
                    unit(color[0]),
                    unit(color[1]),
                    unit(color[2]),
                    fmt_number(paint.stroke_width)
                )
                .as_bytes(),
            );
        }
        match (paint.fill.is_some(), paint.stroke.is_some()) {
            (true, true) => "B",
            (true, false) => "f",
            (false, true) => "S",
            (false, false) => "n",
        }
    }

    fn glyph_text(&mut self, run: &GlyphRun) {
        let Some(text) = run.text.as_deref() else {
            if run.glyphs.as_ref().is_some_and(|glyphs| !glyphs.is_empty()) {
                let mut extra = serde_json::Map::new();
                extra.insert(
                    "font".to_string(),
                    serde_json::Value::String(run.font.clone()),
                );
                extra.insert(
                    "reason".to_string(),
                    serde_json::Value::String("glyph_ids_without_text".to_string()),
                );
                self.report(
                    "ARO-RENDERER-004",
                    "glyph-id-only text run has no text; the run was skipped".to_string(),
                    extra,
                );
            }
            return;
        };
        if text.is_empty() {
            return;
        }
        let font_name = resolve_font_name(self.page, &run.font);
        let embedded = self.embedded;
        let record = embedded.get(&font_name);
        let vertical =
            run.direction == TextDirection::Ttb && run.orientation == Orientation::Upright;
        let language = effective_run_language(run, self.language);
        let (resource, encoder) = match record {
            Some(record) => (
                record.resource.clone(),
                Some(TextEncoder::with_vertical_and_language(
                    &record.embedder,
                    vertical,
                    language,
                )),
            ),
            None => {
                let base = standard_base_font(&font_name);
                (self.fonts.register(base), None)
            }
        };
        if let Some(record) = record {
            let mut missing: Vec<char> = Vec::new();
            for character in text.chars() {
                if character == '\u{200b}' {
                    // Zero-width spaces are layout spacers (emitted as an
                    // advance without a glyph); they need no font glyph.
                    continue;
                }
                if record
                    .embedder
                    .subset_gid_for_codepoint(u32::from(character))
                    == 0
                    && !missing.contains(&character)
                {
                    missing.push(character);
                }
            }
            if !missing.is_empty() {
                let listed: Vec<String> = missing
                    .iter()
                    .map(|character| {
                        format!(
                            "'{}' U+{:04X}",
                            character.escape_default(),
                            u32::from(*character)
                        )
                    })
                    .collect();
                let mut extra = serde_json::Map::new();
                extra.insert(
                    "font".to_string(),
                    serde_json::Value::String(font_name.clone()),
                );
                extra.insert(
                    "codepoints".to_string(),
                    serde_json::Value::Array(
                        missing
                            .iter()
                            .map(|character| serde_json::Value::from(u32::from(*character)))
                            .collect(),
                    ),
                );
                self.report(
                    "ARO-RENDERER-001",
                    format!(
                        "glyph missing from embedded font `{font_name}`: {}",
                        listed.join(", ")
                    ),
                    extra,
                );
            }
        }
        let size = run
            .size
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(12.0);
        let color = self.text_colour(run.style.as_ref());
        let (a, b, c, d) = text_matrix_frame(run.orientation, run.direction);
        let (origin_x, origin_y) = self.pdf_point(run.baseline.x, run.baseline.y);

        self.content.extend_from_slice(b"BT\n");
        self.content
            .extend(format!("/{resource} {} Tf\n", fmt_number(size)).as_bytes());
        self.content.extend(
            format!(
                "{} {} {} rg\n",
                unit(color[0]),
                unit(color[1]),
                unit(color[2])
            )
            .as_bytes(),
        );

        // Right-to-left runs are emitted in visual order: glyphs, their
        // advances and their offsets are reversed so glyph shapes stay
        // unmirrored while the run fills its box left-to-right.
        let rtl = run.direction == TextDirection::Rtl;
        let glyph_chars: Vec<char> = if rtl {
            text.chars().rev().collect()
        } else {
            text.chars().collect()
        };
        let reversed_advances: Vec<f64>;
        let advances: &[f64] = if rtl {
            reversed_advances = run.advances.iter().rev().copied().collect();
            &reversed_advances
        } else {
            &run.advances
        };
        let positioned = glyph_chars.len() > 1
            && advances.len() == glyph_chars.len()
            && advances.iter().all(|value| value.is_finite());
        // Per-glyph offsets are PSM canonical (x right, y down) translations
        // applied to the glyph baseline; convert to PDF user space (x right,
        // y up) as `(+dx, -dy)` when placing each glyph's `Tm`. A single
        // offset value (or an all-equal list) applies to every glyph; a
        // per-glyph list is applied once the run is positioned glyph by
        // glyph. A zero offset list is a no-op.
        let visual_offsets: Option<Vec<Point>> = match run.offsets.as_deref() {
            Some(offsets) if offsets.iter().any(|point| point.x != 0.0 || point.y != 0.0) => {
                if rtl {
                    Some(offsets.iter().rev().copied().collect())
                } else {
                    Some(offsets.to_vec())
                }
            }
            _ => None,
        };
        let mut per_glyph_offsets: Option<Vec<Point>> = None;
        let mut uniform_offset = Point { x: 0.0, y: 0.0 };
        if let Some(offsets) = visual_offsets {
            if offsets.len() == 1 {
                uniform_offset = offsets[0];
            } else if offsets.len() == glyph_chars.len() {
                if positioned {
                    per_glyph_offsets = Some(offsets);
                } else if offsets.iter().all(|point| *point == offsets[0]) {
                    uniform_offset = offsets[0];
                } else {
                    self.report_unapplied_offsets(&font_name, offsets.len(), glyph_chars.len());
                }
            } else {
                self.report_unapplied_offsets(&font_name, offsets.len(), glyph_chars.len());
            }
        }
        if positioned {
            let mut offset = 0.0;
            for (index, character) in glyph_chars.iter().enumerate() {
                if index > 0 {
                    offset += advances[index - 1];
                }
                // Zero-width spaces are used by text layout as advance-only
                // spacers (for example heading number gaps). Keeping their
                // advance while emitting no glyph preserves the visual gap
                // without inserting an invisible character into the text layer.
                if *character == '\u{200b}' {
                    continue;
                }
                let (dx, dy) = match &per_glyph_offsets {
                    Some(offsets) => (offsets[index].x, offsets[index].y),
                    None => (uniform_offset.x, uniform_offset.y),
                };
                let tx = origin_x + a * offset + dx;
                let ty = origin_y + b * offset - dy;
                self.content.extend(
                    format!(
                        "{} {} {} {} {} {} Tm\n",
                        fmt_number(a),
                        fmt_number(b),
                        fmt_number(c),
                        fmt_number(d),
                        fmt_number(tx),
                        fmt_number(ty)
                    )
                    .as_bytes(),
                );
                let mut character_bytes = [0u8; 4];
                let character_text = character.encode_utf8(&mut character_bytes);
                push_glyph_text(&mut self.content, encoder.as_ref(), character_text);
                self.content.extend_from_slice(b" Tj\n");
            }
        } else {
            let tx = origin_x + uniform_offset.x;
            let ty = origin_y - uniform_offset.y;
            self.content.extend(
                format!(
                    "{} {} {} {} {} {} Tm\n",
                    fmt_number(a),
                    fmt_number(b),
                    fmt_number(c),
                    fmt_number(d),
                    fmt_number(tx),
                    fmt_number(ty)
                )
                .as_bytes(),
            );
            if rtl {
                let visual: String = text.chars().rev().collect();
                push_glyph_text(&mut self.content, encoder.as_ref(), &visual);
            } else {
                push_glyph_text(&mut self.content, encoder.as_ref(), text);
            }
            self.content.extend_from_slice(b" Tj\n");
        }
        self.content.extend_from_slice(b"ET\n");
        self.draw_decorations(run, size, origin_x, origin_y);
    }

    /// Reports `ARO-RENDERER-005` for a non-zero offset list that cannot be
    /// mapped onto the run's glyphs (neither one uniform value nor one
    /// value per glyph).
    fn report_unapplied_offsets(
        &mut self,
        font_name: &str,
        offset_count: usize,
        glyph_count: usize,
    ) {
        let mut extra = serde_json::Map::new();
        extra.insert(
            "font".to_string(),
            serde_json::Value::String(font_name.to_string()),
        );
        extra.insert(
            "offset_count".to_string(),
            serde_json::Value::from(offset_count as u64),
        );
        extra.insert(
            "glyph_count".to_string(),
            serde_json::Value::from(glyph_count as u64),
        );
        self.report(
            "ARO-RENDERER-005",
            format!(
                "per-glyph offsets in text run for font `{font_name}` could not be applied by the PDF renderer"
            ),
            extra,
        );
    }

    /// Draws every decoration attached to a run in the run's own text-space
    /// frame. In local coordinates (local `+x` advances along the run's
    /// text direction, local `+y` is the glyph-up side):
    ///
    /// * `underline` — rule at local `y = -size * 0.18` (below the baseline
    ///   horizontally, left of the column for upright vertical runs);
    /// * `overline` — rule at local `y = +size * 0.80`;
    /// * `side-line` — rule at local `y = +size * 0.80` for
    ///   `over`/`top`/`end`/`right` sides, otherwise at
    ///   `y = -size * 0.18` (vertical 專名號/書名號 on the left, horizontal
    ///   under by default; `Left`/`Right` choose the column side in
    ///   vertical runs);
    /// * `emphasis-dot` — a filled circle centred on each glyph's advance
    ///   at local `y = -size * 0.32` (or `+size * 0.32` for
    ///   `over`/`top`/`end`/`right` sides);
    /// * `wavy` — a sine polyline along the run at local
    ///   `y = -size * 0.18`.
    ///
    /// Horizontal runs (identity frame) use the PDF user-space helpers
    /// directly; vertical (`ttb` upright) and rotated runs map the local
    /// geometry through [`text_matrix_frame`]. Rules use weight
    /// `max(size * 0.05, 0.5)` and span the run's advances, mirroring Ruby
    /// `Renderer::Pdf#draw_underline`.
    fn draw_decorations(&mut self, run: &GlyphRun, size: f64, origin_x: f64, origin_y: f64) {
        let decorations = effective_decorations(run);
        if decorations.is_empty() {
            return;
        }
        let Some(text) = run.text.as_deref() else {
            return;
        };
        let char_count = text.chars().count();
        let reversed_advances: Vec<f64>;
        let source_advances: &[f64] = if run.direction == TextDirection::Rtl {
            reversed_advances = run.advances.iter().rev().copied().collect();
            &reversed_advances
        } else {
            &run.advances
        };
        let advances = (char_count > 0
            && source_advances.len() == char_count
            && source_advances.iter().all(|advance| advance.is_finite()))
        .then_some(source_advances);
        let width = match advances {
            Some(advances) => advances.iter().sum(),
            None => char_count as f64 * size * 0.5,
        };
        if !width.is_finite() || width <= 0.0 {
            return;
        }
        let weight = (size * 0.05).max(0.5);
        let horizontal =
            run.orientation != Orientation::Rotated && run.direction != TextDirection::Ttb;
        if horizontal {
            for decoration in &decorations {
                match decoration.kind {
                    RunDecorationKind::Underline => {
                        self.draw_rule(origin_x, origin_x + width, origin_y - size * 0.18, weight);
                    }
                    RunDecorationKind::Overline => {
                        self.draw_rule(origin_x, origin_x + width, origin_y + size * 0.80, weight);
                    }
                    RunDecorationKind::SideLine => {
                        let y = if decoration_side_above(decoration.side) {
                            origin_y + size * 0.80
                        } else {
                            origin_y - size * 0.18
                        };
                        self.draw_rule(origin_x, origin_x + width, y, weight);
                    }
                    RunDecorationKind::EmphasisDot => {
                        self.draw_emphasis_dots(
                            origin_x,
                            origin_y - size * 0.32,
                            size,
                            char_count,
                            advances,
                        );
                    }
                    RunDecorationKind::Wavy => {
                        self.draw_wavy_rule(origin_x, origin_y - size * 0.18, width, size, weight);
                    }
                }
            }
            return;
        }
        let (a, b, c, d) = text_matrix_frame(run.orientation, run.direction);
        let frame = DecorationFrame {
            origin_x,
            origin_y,
            a,
            b,
            c,
            d,
        };
        for decoration in &decorations {
            match decoration.kind {
                RunDecorationKind::Underline => {
                    self.draw_frame_rule(&frame, width, -size * 0.18, weight);
                }
                RunDecorationKind::Overline => {
                    self.draw_frame_rule(&frame, width, size * 0.80, weight);
                }
                RunDecorationKind::SideLine => {
                    let y = if decoration_side_above(decoration.side) {
                        size * 0.80
                    } else {
                        -size * 0.18
                    };
                    self.draw_frame_rule(&frame, width, y, weight);
                }
                RunDecorationKind::EmphasisDot => {
                    let y = if decoration_side_above(decoration.side) {
                        size * 0.32
                    } else {
                        -size * 0.32
                    };
                    self.draw_frame_emphasis_dots(&frame, y, size, char_count, advances);
                }
                RunDecorationKind::Wavy => {
                    self.draw_frame_wavy_rule(&frame, width, -size * 0.18, size, weight);
                }
            }
        }
    }

    /// Draws one straight rule in the run's text-space frame from local
    /// `(0, y)` to `(width, y)`.
    fn draw_frame_rule(&mut self, frame: &DecorationFrame, width: f64, local_y: f64, weight: f64) {
        let (x1, y1) = frame.point(0.0, local_y);
        let (x2, y2) = frame.point(width, local_y);
        self.content.extend(
            format!(
                "q\n0 0 0 RG\n{} w\n{} {} m {} {} l\nS\nQ\n",
                fmt_number(weight),
                fmt_number(x1),
                fmt_number(y1),
                fmt_number(x2),
                fmt_number(y2)
            )
            .as_bytes(),
        );
    }

    /// Draws one filled circle per glyph in the run's text-space frame,
    /// centred on each glyph's advance at local `y = centre_y`.
    fn draw_frame_emphasis_dots(
        &mut self,
        frame: &DecorationFrame,
        centre_y: f64,
        size: f64,
        char_count: usize,
        advances: Option<&[f64]>,
    ) {
        if char_count == 0 {
            return;
        }
        let radius = (size * 0.06).max(0.5);
        let kappa = radius * 0.552_284_749_8;
        let mut block = String::from("q\n0 0 0 rg\n");
        let mut cursor = 0.0;
        for index in 0..char_count {
            let advance = advances
                .and_then(|advances| advances.get(index).copied())
                .unwrap_or(size * 0.5);
            let (cx, cy) = frame.point(cursor + advance / 2.0, centre_y);
            push_emphasis_circle(&mut block, cx, cy, radius, kappa);
            cursor += advance;
        }
        block.push_str("Q\n");
        self.content.extend(block.as_bytes());
    }

    /// Draws a sine-wave polyline along the run's text-space frame at local
    /// `y = local_y`: amplitude `size * 0.06`, wavelength `size * 0.5`,
    /// sampled eight times per wavelength.
    fn draw_frame_wavy_rule(
        &mut self,
        frame: &DecorationFrame,
        width: f64,
        local_y: f64,
        size: f64,
        weight: f64,
    ) {
        let amplitude = size * 0.06;
        let wavelength = size * 0.5;
        let step = (wavelength / 8.0).max(0.25);
        let segments = (width / step).ceil().max(1.0) as usize;
        let mut path = String::new();
        for index in 0..=segments {
            let position = width * index as f64 / segments as f64;
            let wave_y =
                local_y + amplitude * (2.0 * std::f64::consts::PI * position / wavelength).sin();
            let (x, y) = frame.point(position, wave_y);
            let operator = if index == 0 { "m" } else { "l" };
            path.push_str(&format!(
                "{} {} {}\n",
                fmt_number(x),
                fmt_number(y),
                operator
            ));
        }
        self.content
            .extend(format!("q\n0 0 0 RG\n{} w\n{}S\nQ\n", fmt_number(weight), path).as_bytes());
    }

    /// Draws one straight rule from `(x1, y)` to `(x2, y)` in black.
    fn draw_rule(&mut self, x1: f64, x2: f64, y: f64, weight: f64) {
        self.content.extend(
            format!(
                "q\n0 0 0 RG\n{} w\n{} {} m {} {} l\nS\nQ\n",
                fmt_number(weight),
                fmt_number(x1),
                fmt_number(y),
                fmt_number(x2),
                fmt_number(y)
            )
            .as_bytes(),
        );
    }

    /// Draws one filled circle of `radius` per glyph, centred on each
    /// glyph's advance (falling back to `size * 0.5` per glyph). Each
    /// circle is four cubic Béziers with the standard `0.5522847498`
    /// control-point factor.
    fn draw_emphasis_dots(
        &mut self,
        origin_x: f64,
        centre_y: f64,
        size: f64,
        char_count: usize,
        advances: Option<&[f64]>,
    ) {
        if char_count == 0 {
            return;
        }
        let radius = (size * 0.06).max(0.5);
        let kappa = radius * 0.552_284_749_8;
        let mut block = String::from("q\n0 0 0 rg\n");
        let mut cursor = origin_x;
        for index in 0..char_count {
            let advance = advances
                .and_then(|advances| advances.get(index).copied())
                .unwrap_or(size * 0.5);
            let cx = cursor + advance / 2.0;
            push_emphasis_circle(&mut block, cx, centre_y, radius, kappa);
            cursor += advance;
        }
        block.push_str("Q\n");
        self.content.extend(block.as_bytes());
    }

    /// Draws a sine-wave polyline below the baseline: amplitude
    /// `size * 0.06`, wavelength `size * 0.5`, sampled eight times per
    /// wavelength.
    fn draw_wavy_rule(&mut self, x0: f64, y0: f64, width: f64, size: f64, weight: f64) {
        let amplitude = size * 0.06;
        let wavelength = size * 0.5;
        let step = (wavelength / 8.0).max(0.25);
        let segments = (width / step).ceil().max(1.0) as usize;
        let mut path = String::new();
        for index in 0..=segments {
            let position = width * index as f64 / segments as f64;
            let x = x0 + position;
            let y = y0 + amplitude * (2.0 * std::f64::consts::PI * position / wavelength).sin();
            let operator = if index == 0 { "m" } else { "l" };
            path.push_str(&format!(
                "{} {} {}\n",
                fmt_number(x),
                fmt_number(y),
                operator
            ));
        }
        self.content
            .extend(format!("q\n0 0 0 RG\n{} w\n{}S\nQ\n", fmt_number(weight), path).as_bytes());
    }

    fn text_colour(&self, style: Option<&Style>) -> [u8; 3] {
        fill_attr(style)
            .as_deref()
            .and_then(|text| self.resolve_colour(text))
            .unwrap_or([0, 0, 0])
    }

    fn resolve_colour(&self, text: &str) -> Option<[u8; 3]> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(hex) = self
            .page
            .resources
            .colours
            .as_ref()
            .and_then(|colours| colours.get(trimmed))
        {
            if let Some(colour) = parse_hex_colour(hex) {
                return Some(colour);
            }
        }
        if let Some(colour) = parse_hex_colour(trimmed) {
            return Some(colour);
        }
        if let Some(inner) = trimmed
            .strip_prefix("rgb(")
            .or_else(|| trimmed.strip_prefix("RGB("))
            .and_then(|rest| rest.strip_suffix(')'))
        {
            let parts: Vec<&str> = inner
                .split(|ch: char| ch == ',' || ch.is_whitespace())
                .filter(|part| !part.is_empty())
                .collect();
            if parts.len() == 3 {
                if let (Ok(r), Ok(g), Ok(b)) = (
                    parts[0].parse::<i64>(),
                    parts[1].parse::<i64>(),
                    parts[2].parse::<i64>(),
                ) {
                    let clamp = |value: i64| value.clamp(0, 255) as u8;
                    return Some([clamp(r), clamp(g), clamp(b)]);
                }
            }
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "black" => Some([0, 0, 0]),
            "white" => Some([255, 255, 255]),
            "red" => Some([255, 0, 0]),
            "green" => Some([0, 128, 0]),
            "blue" => Some([0, 0, 255]),
            "gray" | "grey" => Some([128, 128, 128]),
            _ => None,
        }
    }

    fn begin_annotation(
        &mut self,
        kind: AnnotationOpKind,
        rect: Option<crate::common::Rect>,
        target: &Option<AnnotationTarget>,
    ) {
        match kind {
            // Annotation text bodies (`PlacedAnnotation` notes) render as
            // layer-grouped glyph text already; there is no PDF annotation
            // object to create.
            AnnotationOpKind::Note => return,
            AnnotationOpKind::Field => {
                let mut extra = serde_json::Map::new();
                extra.insert(
                    "annotation_kind".to_string(),
                    serde_json::Value::String("field".to_string()),
                );
                self.report(
                    "ARO-RENDERER-006",
                    "annotation kind `field` has no PDF representation; annotation skipped"
                        .to_string(),
                    extra,
                );
                return;
            }
            AnnotationOpKind::Link => {}
        }
        let Some(rect) = rect else {
            let mut extra = serde_json::Map::new();
            extra.insert(
                "reason".to_string(),
                serde_json::Value::String("missing_rect".to_string()),
            );
            self.report(
                "ARO-RENDERER-006",
                "link annotation has no rect; annotation skipped".to_string(),
                extra,
            );
            return;
        };
        let Some(target) = annotation_target(target) else {
            let mut extra = serde_json::Map::new();
            extra.insert(
                "reason".to_string(),
                serde_json::Value::String("missing_target".to_string()),
            );
            self.report(
                "ARO-RENDERER-006",
                "link annotation has no href or GoTo target; annotation skipped".to_string(),
                extra,
            );
            return;
        };
        if matches!(&target, LinkTarget::Uri(uri) if uri.is_empty()) {
            let mut extra = serde_json::Map::new();
            extra.insert(
                "reason".to_string(),
                serde_json::Value::String("missing_target".to_string()),
            );
            self.report(
                "ARO-RENDERER-006",
                "link annotation has an empty href target; annotation skipped".to_string(),
                extra,
            );
            return;
        }
        let (x1, y1) = self.pdf_point(rect.x, rect.y);
        let (x2, y2) = self.pdf_point(rect.x + rect.width, rect.y + rect.height);
        self.annotations.push(LinkAnnotation {
            rect: [x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)],
            target,
            enclosing_mcid: self.marked_stack.last().copied(),
        });
    }
}

/// Resolve a PPS font resource id (e.g. "F1") to its font name through the
/// page's resource table, falling back to the raw key or Helvetica.
fn resolve_font_name(page: &PagePresentation, key: &str) -> String {
    if let Some(name) = page
        .resources
        .fonts
        .as_ref()
        .and_then(|fonts| fonts.get(key))
        .map(|font| font.name.clone())
        .filter(|name| !name.is_empty())
    {
        return name;
    }
    if key.is_empty() {
        "Helvetica".to_string()
    } else {
        key.to_string()
    }
}

/// Render one page's ops into its content stream, registering fonts and
/// images in the shared document registries.
fn render_page(
    page: &PagePresentation,
    width: f64,
    height: f64,
    registries: &mut RenderRegistries,
    embedded: &EmbeddedFontSet,
    language: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<RenderedPage> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(ModelError::Validation(format!(
            "invalid PDF page size {width} x {height}"
        )));
    }
    let mut renderer = Renderer::new(
        page,
        height,
        &mut registries.fonts,
        &mut registries.images,
        &mut registries.layers,
        embedded,
        diagnostics,
    );
    renderer.language = language;
    renderer.render();
    Ok(RenderedPage {
        width,
        height,
        content: renderer.content,
        annotations: renderer.annotations,
        xobjects: renderer.xobjects,
        layers: renderer.page_layers,
    })
}

/// Serialize `document` as a PDF with a classic cross-reference table: header,
/// indirect objects in object-number order, `xref`, `trailer`, `startxref` and
/// `%%EOF`.
fn assemble(document: &Document) -> Result<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-2.0\n");
    out.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");

    let mut oids: Vec<i64> = document
        .objects
        .keys()
        .copied()
        .filter(|oid| *oid > 0)
        .collect();
    oids.sort_unstable();

    let mut offsets: BTreeMap<i64, (usize, i64)> = BTreeMap::new();
    for oid in &oids {
        let Some(object) = document.objects.get(oid) else {
            continue;
        };
        offsets.insert(*oid, (out.len(), object.gen));
        out.extend_from_slice(&eikogram_pdf::serialize_indirect(object));
    }

    let id = file_identifier(&out);
    let xref_offset = out.len();
    let size = oids.last().copied().unwrap_or(0) + 1;
    out.extend_from_slice(b"xref\n");
    out.extend_from_slice(format!("0 {size}\n").as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for oid in 1..size {
        match offsets.get(&oid) {
            Some((offset, generation)) => {
                out.extend_from_slice(format!("{offset:010} {generation:05} n \n").as_bytes());
            }
            None => out.extend_from_slice(b"0000000000 65535 f \n"),
        }
    }

    let mut trailer_entries: Vec<(Value, Value)> = Vec::new();
    if let Some(Value::Dictionary(entries)) = &document.trailer {
        for (key, value) in entries {
            if matches!(key, Value::Name(name) if name == b"Size") {
                continue;
            }
            trailer_entries.push((key.clone(), value.clone()));
        }
    }
    let has_id = trailer_entries
        .iter()
        .any(|(key, _)| matches!(key, Value::Name(name) if name == b"ID"));
    if !has_id {
        trailer_entries.push((
            Value::name(b"ID"),
            Value::Array(vec![Value::HexString(id.clone()), Value::HexString(id)]),
        ));
    }
    trailer_entries.push((Value::name(b"Size"), Value::Integer(size)));
    let trailer_bytes = eikogram_pdf::serialize(&Value::Dictionary(trailer_entries))?;
    out.extend_from_slice(b"trailer\n");
    out.extend_from_slice(&trailer_bytes);
    out.extend_from_slice(format!("\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes());
    Ok(out)
}

/// Deterministic 16-byte trailer `/ID` derived from the serialized objects.
fn file_identifier(body: &[u8]) -> Vec<u8> {
    let first = fnv1a64(body);
    let second = fnv1a64(&first.to_le_bytes());
    let mut bytes = Vec::with_capacity(16);
    bytes.extend_from_slice(&first.to_be_bytes());
    bytes.extend_from_slice(&second.to_be_bytes());
    bytes
}

fn fill_attr(style: Option<&Style>) -> Option<String> {
    style.and_then(|style| {
        style
            .extra
            .get("fill_color")
            .and_then(|value| value.as_str())
            .map(str::to_string)
            .or_else(|| style.color.clone())
    })
}

fn normalize_rect(rect: crate::common::Rect) -> crate::common::Rect {
    let (x, width) = if rect.width < 0.0 {
        (rect.x + rect.width, -rect.width)
    } else {
        (rect.x, rect.width)
    };
    let (y, height) = if rect.height < 0.0 {
        (rect.y + rect.height, -rect.height)
    } else {
        (rect.y, rect.height)
    };
    crate::common::Rect {
        x,
        y,
        width,
        height,
    }
}

fn annotation_target(target: &Option<AnnotationTarget>) -> Option<LinkTarget> {
    match target.as_ref()? {
        AnnotationTarget::Text(text) => Some(LinkTarget::Uri(text.clone().into_bytes())),
        AnnotationTarget::Structured(map) => {
            if let Some(href) = map
                .get("href")
                .or_else(|| map.get("url"))
                .or_else(|| map.get("uri"))
                .and_then(|value| value.as_str())
            {
                return Some(LinkTarget::Uri(href.as_bytes().to_vec()));
            }
            ["goto", "dest", "destination"]
                .into_iter()
                .find_map(|key| map.get(key))
                .and_then(destination_page)
                .map(|page| LinkTarget::Destination { page })
        }
    }
}

/// Parses a GoTo destination target: a 1-based page number, or an object
/// carrying `{ "page": n }` (with optional extra keys ignored for now).
fn destination_page(value: &serde_json::Value) -> Option<u32> {
    match value {
        serde_json::Value::Number(number) => number
            .as_u64()
            .and_then(|page| u32::try_from(page).ok())
            .filter(|page| *page >= 1),
        serde_json::Value::Object(map) => map.get("page").and_then(destination_page),
        _ => None,
    }
}

/// Map a resource font name to a PDF standard-14 Type1 base font name.
fn standard_base_font(name: &str) -> &'static str {
    let lower = name.trim().to_ascii_lowercase().replace('_', "-");
    if lower.is_empty() {
        return "Helvetica";
    }
    if lower.contains("symbol") {
        return "Symbol";
    }
    if lower.contains("zapf") || lower.contains("dingbat") {
        return "ZapfDingbats";
    }
    let family = if lower.contains("courier") || lower.contains("mono") {
        "Courier"
    } else if lower.contains("times")
        || (lower.contains("serif") && !lower.contains("sans"))
        || lower.contains("roman")
    {
        "Times"
    } else {
        "Helvetica"
    };
    let bold = lower.contains("bold") || lower.contains("demi") || lower.contains("black");
    let italic = lower.contains("italic") || lower.contains("oblique");
    match (family, bold, italic) {
        ("Times", true, true) => "Times-BoldItalic",
        ("Times", true, false) => "Times-Bold",
        ("Times", false, true) => "Times-Italic",
        ("Times", false, false) => "Times-Roman",
        ("Courier", true, true) => "Courier-BoldOblique",
        ("Courier", true, false) => "Courier-Bold",
        ("Courier", false, true) => "Courier-Oblique",
        ("Courier", false, false) => "Courier",
        (_, true, true) => "Helvetica-BoldOblique",
        (_, true, false) => "Helvetica-Bold",
        (_, false, true) => "Helvetica-Oblique",
        _ => "Helvetica",
    }
}

fn sanitize_name(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '+') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "Span".to_string()
    } else {
        cleaned
    }
}

fn parse_hex_colour(text: &str) -> Option<[u8; 3]> {
    let hex = text.trim().trim_start_matches('#');
    if !hex.is_ascii() {
        return None;
    }
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some([r, g, b])
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some([r, g, b])
        }
        _ => None,
    }
}

/// Emits the text payload for a `Tj` operation: 2-byte glyph ids as a hex
/// string for an embedded Identity-H font, or a WinAnsi literal string for
/// a standard-14 font.
fn push_glyph_text(out: &mut Vec<u8>, encoder: Option<&TextEncoder<'_>>, text: &str) {
    match encoder {
        Some(encoder) => push_hex_bytes(out, &encoder.encode(text)),
        None => push_text(out, text),
    }
}

fn push_hex_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.push(b'<');
    for byte in bytes {
        out.extend_from_slice(format!("{byte:02X}").as_bytes());
    }
    out.push(b'>');
}

fn push_text(out: &mut Vec<u8>, text: &str) {
    out.push(b'(');
    for character in text.chars() {
        let byte = winansi_byte(character);
        match byte {
            b'\\' | b'(' | b')' => {
                out.push(b'\\');
                out.push(byte);
            }
            other => out.push(other),
        }
    }
    out.push(b')');
}

fn winansi_byte(character: char) -> u8 {
    match character {
        '\n' | '\r' | '\t' => b' ',
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201C}' => 0x93,
        '\u{201D}' => 0x94,
        '\u{2026}' => 0x85,
        '\u{20AC}' => 0x80,
        other => {
            let code = other as u32;
            if (0x20..=0x7E).contains(&code) || (0xA0..=0xFF).contains(&code) {
                code as u8
            } else {
                b'?'
            }
        }
    }
}

fn unit(channel: u8) -> String {
    fmt_number(f64::from(channel) / 255.0)
}

fn fmt_number(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let mut text = format!("{value:.6}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" || text.is_empty() {
        "0".to_string()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_text_layer_reads_positions_and_class_styles() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
            <defs><style>.st0 { font-size: 12px; font-weight: 700; } .st1 { font-style: italic; }</style></defs>
            <text class="st0" transform="translate(10 20)"><tspan x="0" y="0">First line</tspan><tspan x="0" y="12">Second line</tspan></text>
            <text class="st1" transform="translate(30 50)">Italic label</text>
        </svg>"#;
        let layer = svg_text_layer(svg);
        assert_eq!(layer.view_box, (0.0, 0.0, 200.0, 100.0));
        assert_eq!(layer.items.len(), 3);
        assert_eq!(layer.items[0].text, "First line");
        assert_pairs(&layer.items[0], 10.0, 20.0, 12.0);
        assert!(layer.items[0].bold);
        assert_eq!(layer.items[1].text, "Second line");
        assert_pairs(&layer.items[1], 10.0, 32.0, 12.0);
        assert_eq!(layer.items[2].text, "Italic label");
        assert_pairs(&layer.items[2], 30.0, 50.0, 10.0);
        assert!(layer.items[2].italic);
    }

    fn assert_pairs(item: &SvgTextItem, x: f64, y: f64, size: f64) {
        assert!((item.x - x).abs() < 1e-9, "x {} vs {x}", item.x);
        assert!((item.y - y).abs() < 1e-9, "y {} vs {y}", item.y);
        assert!((item.font_size - size).abs() < 1e-9);
    }
}
