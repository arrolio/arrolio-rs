//! JSON-level foreign-function interface shared by the language bindings.
//!
//! Every binding (Ruby through magnus, WebAssembly through wasm-bindgen, the
//! C ABI in the `arrolio-ffi` crate, and the pure-Python ctypes wrapper)
//! calls the same three-argument surface:
//!
//! ```text
//! entry_point(input, flavor_dir, options_json) -> artifact
//! ```
//!
//! `options_json` is an optional JSON object:
//!
//! | key                 | type          | meaning                                          |
//! |---------------------|---------------|--------------------------------------------------|
//! | `input_path`        | string        | source document path used for image resolution   |
//! | `extra_image_dirs`  | list of strings | additional image search directories            |
//! | `logo_path`         | string        | explicit logo image path                         |
//! | `strict`            | bool          | turn recoverable findings into errors            |
//! | `max_passes`        | integer >= 1  | multi-pass resolver pass limit                   |
//! | `metadata`          | object        | document metadata merged into the layout pass    |
//! | `conformance`       | string        | PDF conformance claim for `render_pdf`           |
//! | `flavor`            | object        | in-memory flavor (`layout_spec`, `adapter_rules`, `flow_rules`, `name`) used instead of reading `flavor_dir` from disk — required by the WebAssembly runtime |
//!
//! Unknown option keys are rejected so a misspelled option never silently
//! falls back to a default.

use std::sync::Arc;

use serde_json::Value;

use crate::config_driven_pipeline::ConfigDrivenPipeline;
use crate::content_model::Metadata;
use crate::error::{ModelError, Result};
use crate::facade;
use crate::render_pdf::PdfConformance;
use crate::stream::{LayoutRules, StreamLayout};

#[cfg(feature = "ruby")]
pub mod ruby;

#[cfg(feature = "wasm")]
pub mod wasm;

/// Engine crate version reported by every binding.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// In-memory flavor configuration (YAML or JSON text per file).
#[derive(Debug, Clone, Default)]
pub struct FlavorSources {
    /// Flavor name (used in labels and diagnostics).
    pub name: String,
    /// `layout_spec.yml` contents.
    pub layout_spec: String,
    /// `adapter_rules.yml` contents.
    pub adapter_rules: String,
    /// `flow_rules.yml` contents.
    pub flow_rules: String,
}

/// Options decoded from the bindings' `options_json` argument.
#[derive(Debug, Clone, Default)]
pub struct CallOptions {
    /// Source document path used for image resolution.
    pub input_path: Option<String>,
    /// Additional image search directories.
    pub extra_image_dirs: Vec<String>,
    /// Explicit logo image path.
    pub logo_path: Option<String>,
    /// Whether recoverable findings become errors.
    pub strict: bool,
    /// Multi-pass resolver pass limit.
    pub max_passes: Option<u32>,
    /// Document metadata merged into the layout pass.
    pub metadata: Metadata,
    /// PDF conformance profile claimed by `render_pdf`.
    pub conformance: PdfConformance,
    /// In-memory flavor sources; when set, `flavor_dir` is not read.
    pub flavor: Option<FlavorSources>,
}

fn option_error(message: impl Into<String>) -> ModelError {
    ModelError::Validation(message.into())
}

fn string_option(key: &str, value: &Value) -> Result<String> {
    value
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| option_error(format!("option `{key}` must be a string")))
}

fn metadata_option(value: &Value) -> Result<Metadata> {
    let object = match value {
        Value::Null => return Ok(Metadata::new()),
        Value::Object(object) => object,
        Value::String(text) => {
            let parsed: Value = serde_json::from_str(text)?;
            return metadata_option(&parsed);
        }
        _ => {
            return Err(option_error(
                "option `metadata` must be an object or a JSON object string",
            ))
        }
    };
    Ok(object
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

fn flavor_option(value: &Value) -> Result<FlavorSources> {
    let object = value
        .as_object()
        .ok_or_else(|| option_error("option `flavor` must be an object"))?;
    let text = |key: &str| -> Result<String> {
        let entry = object
            .get(key)
            .ok_or_else(|| option_error(format!("option `flavor.{key}` is required")))?;
        string_or_object_text(&format!("flavor.{key}"), entry)
    };
    let name = match object.get("name") {
        Some(Value::String(name)) => name.clone(),
        None | Some(Value::Null) => String::new(),
        Some(_) => return Err(option_error("option `flavor.name` must be a string")),
    };
    Ok(FlavorSources {
        name,
        layout_spec: text("layout_spec")?,
        adapter_rules: text("adapter_rules")?,
        flow_rules: text("flow_rules")?,
    })
}

fn string_or_object_text(key: &str, value: &Value) -> Result<String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Object(_) => Ok(serde_json::to_string(value)?),
        _ => Err(option_error(format!(
            "option `{key}` must be a string or an object"
        ))),
    }
}

fn conformance_option(value: &Value) -> Result<PdfConformance> {
    let name = value
        .as_str()
        .ok_or_else(|| option_error("option `conformance` must be a string"))?
        .to_ascii_lowercase()
        .replace(['-', '_'], "");
    match name.as_str() {
        "none" | "" => Ok(PdfConformance::None),
        "pdfa4" => Ok(PdfConformance::PdfA4),
        "pdfa4f" => Ok(PdfConformance::PdfA4f),
        "pdfa4e" => Ok(PdfConformance::PdfA4e),
        "pdfua2" => Ok(PdfConformance::PdfUa2),
        "wtpdf1r" | "wtpdfreuse" => Ok(PdfConformance::WtpdfReuse),
        "wtpdf1a" | "wtpdfaccessibility" => Ok(PdfConformance::WtpdfAccessibility),
        other => Err(option_error(format!(
            "unknown conformance profile `{other}` (expected none, pdfa4, pdfa4f, \
             pdfa4e, pdfua2, wtpdf1r or wtpdf1a)"
        ))),
    }
}

/// Decodes the bindings' `options_json` argument.
///
/// `None`, an empty string and `"null"` all mean "no options".
///
/// # Errors
///
/// Returns [`ModelError::Json`] for malformed JSON and
/// [`ModelError::Validation`] for a non-object value, an unknown key or an
/// option with the wrong type.
pub fn parse_options(options_json: Option<&str>) -> Result<CallOptions> {
    let mut options = CallOptions::default();
    let text = match options_json.map(str::trim) {
        None | Some("") | Some("null") => return Ok(options),
        Some(text) => text,
    };
    let value: Value = serde_json::from_str(text)?;
    let object = value
        .as_object()
        .ok_or_else(|| option_error("options must be a JSON object"))?;
    for (key, value) in object {
        match key.as_str() {
            "input_path" => options.input_path = Some(string_option(key, value)?),
            "extra_image_dirs" => {
                let items = value
                    .as_array()
                    .ok_or_else(|| option_error("option `extra_image_dirs` must be an array"))?;
                options.extra_image_dirs = items
                    .iter()
                    .map(|item| {
                        item.as_str().map(str::to_string).ok_or_else(|| {
                            option_error("option `extra_image_dirs` entries must be strings")
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
            }
            "logo_path" => options.logo_path = Some(string_option(key, value)?),
            "strict" => {
                options.strict = value
                    .as_bool()
                    .ok_or_else(|| option_error("option `strict` must be a boolean"))?;
            }
            "max_passes" => {
                let passes = value
                    .as_u64()
                    .filter(|passes| *passes >= 1 && *passes <= u64::from(u32::MAX))
                    .ok_or_else(|| {
                        option_error("option `max_passes` must be a positive integer")
                    })?;
                options.max_passes = Some(passes as u32);
            }
            "metadata" => options.metadata = metadata_option(value)?,
            "conformance" => options.conformance = conformance_option(value)?,
            "flavor" => options.flavor = Some(flavor_option(value)?),
            other => {
                return Err(option_error(format!("unknown option `{other}`")));
            }
        }
    }
    Ok(options)
}

impl CallOptions {
    /// Builds the flavor pipeline configured by these options.
    ///
    /// Uses the in-memory `flavor` sources when present, otherwise loads
    /// `flavor_dir` from disk.
    ///
    /// # Errors
    ///
    /// Returns the flavor loading errors of [`ConfigDrivenPipeline::new`]
    /// or [`ConfigDrivenPipeline::from_sources`].
    pub fn pipeline(&self, flavor_dir: &str) -> Result<ConfigDrivenPipeline> {
        let mut pipeline = match &self.flavor {
            Some(flavor) => ConfigDrivenPipeline::from_sources(
                flavor.name.clone(),
                &flavor.layout_spec,
                &flavor.adapter_rules,
                &flavor.flow_rules,
            )?,
            None => ConfigDrivenPipeline::new(flavor_dir)?,
        };
        if let Some(input_path) = &self.input_path {
            pipeline = pipeline.with_input_path(input_path.clone());
        }
        if !self.extra_image_dirs.is_empty() {
            pipeline = pipeline.with_extra_image_dirs(self.extra_image_dirs.clone());
        }
        if let Some(logo_path) = &self.logo_path {
            pipeline = pipeline.with_logo_path(logo_path.clone());
        }
        if self.strict {
            pipeline = pipeline.with_strict(true);
        }
        if let Some(max_passes) = self.max_passes {
            pipeline = pipeline.with_max_passes(max_passes);
        }
        Ok(pipeline)
    }
}

/// A flavor pipeline plus decoded call options, reusable across calls.
///
/// Bindings with a handle-based API (the C ABI's `ArrolioPipeline`) load the
/// flavor once and run many documents through the same session.
pub struct Session {
    pipeline: ConfigDrivenPipeline,
    options: CallOptions,
}

impl Session {
    /// Loads the flavor directory and decodes the call options.
    ///
    /// # Errors
    ///
    /// Returns option-decoding errors and the flavor loading errors of
    /// [`ConfigDrivenPipeline::new`].
    pub fn new(flavor_dir: &str, options_json: Option<&str>) -> Result<Self> {
        let options = parse_options(options_json)?;
        let pipeline = options.pipeline(flavor_dir)?;
        Ok(Self { pipeline, options })
    }

    /// The decoded call options.
    pub fn options(&self) -> &CallOptions {
        &self.options
    }

    /// The loaded flavor pipeline.
    pub fn pipeline(&self) -> &ConfigDrivenPipeline {
        &self.pipeline
    }

    /// Runs the layout passes and lowering.
    pub fn layout(&self, xml: &str) -> Result<facade::PipelineOutput> {
        facade::layout_flavor(xml, &self.pipeline, &self.options.metadata)
    }

    /// Canonical `layout.json` (PSM) artifact.
    pub fn layout_json(&self, xml: &str) -> Result<String> {
        self.layout(xml)?.layout_json()
    }

    /// Canonical PPS artifact.
    pub fn pps_json(&self, xml: &str) -> Result<String> {
        self.layout(xml)?.pps_json()
    }

    /// Canonical `diagnostics.json` artifact.
    pub fn diagnostics_json(&self, xml: &str) -> Result<String> {
        self.layout(xml)?.diagnostics_json()
    }

    /// Canonical `content.json` artifact.
    pub fn content_json(&self, xml: &str) -> Result<String> {
        let content = facade::content_from_xml(xml, &self.pipeline)?;
        facade::content_json(&content)
    }

    /// Multi-page PDF bytes claiming the configured conformance profile.
    pub fn render_pdf(&self, xml: &str) -> Result<Vec<u8>> {
        Ok(facade::render_pdf_report(
            xml,
            &self.pipeline,
            &self.options.metadata,
            self.options.conformance,
        )?
        .bytes)
    }

    /// SVG preview documents, one per PPS page.
    pub fn render_svg_pages(&self, xml: &str) -> Result<Vec<String>> {
        Ok(facade::render_svg_pages(&self.layout(xml)?))
    }

    /// Fixed-layout HTML5 document.
    pub fn render_html(&self, xml: &str) -> Result<String> {
        Ok(facade::render_fixed_layout_html(&self.layout(xml)?))
    }

    /// Fixed-layout (pre-paginated) EPUB 3 bytes.
    pub fn render_epub(&self, xml: &str) -> Result<Vec<u8>> {
        facade::render_fixed_layout_epub(&self.layout(xml)?)
    }

    /// Reflowable HTML5 document: the Content + CSS streamed projection
    /// (never reads PSM/PPS geometry).
    pub fn render_html_reflowable(&self, xml: &str) -> Result<String> {
        let content = facade::content_from_xml(xml, &self.pipeline)?;
        Ok(crate::render_html::render_reflowable_html(&content))
    }

    /// Reflowable EPUB 3 bytes: the Content + CSS streamed projection
    /// (never reads PSM/PPS geometry).
    pub fn render_epub_reflowable(&self, xml: &str) -> Result<Vec<u8>> {
        let content = facade::content_from_xml(xml, &self.pipeline)?;
        crate::epub::render_epub(&content)
    }

    /// Web Publication manifest JSON for the streamed publication.
    pub fn render_webpub(&self, xml: &str) -> Result<String> {
        let content = facade::content_from_xml(xml, &self.pipeline)?;
        crate::webpub::render_manifest(&content)
    }
}

/// Runs the flavor pipeline and returns the canonical `layout.json` (PSM)
/// artifact.
pub fn layout_json(xml: &str, flavor_dir: &str, options_json: Option<&str>) -> Result<String> {
    Session::new(flavor_dir, options_json)?.layout_json(xml)
}

/// Runs the flavor pipeline and returns the canonical PPS artifact.
pub fn pps_json(xml: &str, flavor_dir: &str, options_json: Option<&str>) -> Result<String> {
    Session::new(flavor_dir, options_json)?.pps_json(xml)
}

/// Runs the flavor pipeline and returns the canonical `diagnostics.json`
/// artifact.
pub fn diagnostics_json(xml: &str, flavor_dir: &str, options_json: Option<&str>) -> Result<String> {
    Session::new(flavor_dir, options_json)?.diagnostics_json(xml)
}

/// Converts flavor XML into the `Content` model and returns the canonical
/// `content.json` artifact.
pub fn content_json(xml: &str, flavor_dir: &str, options_json: Option<&str>) -> Result<String> {
    Session::new(flavor_dir, options_json)?.content_json(xml)
}

/// Renders flavor XML to multi-page PDF bytes, claiming the conformance
/// profile from `options` (none by default).
pub fn render_pdf(xml: &str, flavor_dir: &str, options_json: Option<&str>) -> Result<Vec<u8>> {
    Session::new(flavor_dir, options_json)?.render_pdf(xml)
}

/// Renders the PPS pages of the flavor pipeline as SVG preview documents,
/// one per page in page order.
pub fn render_svg_pages(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<&str>,
) -> Result<Vec<String>> {
    Session::new(flavor_dir, options_json)?.render_svg_pages(xml)
}

/// Renders the flavor pipeline as a fixed-layout HTML5 document.
pub fn render_html(xml: &str, flavor_dir: &str, options_json: Option<&str>) -> Result<String> {
    Session::new(flavor_dir, options_json)?.render_html(xml)
}

/// Packages the flavor pipeline as a fixed-layout (pre-paginated) EPUB 3.
pub fn render_epub(xml: &str, flavor_dir: &str, options_json: Option<&str>) -> Result<Vec<u8>> {
    Session::new(flavor_dir, options_json)?.render_epub(xml)
}

/// Renders the flavor pipeline as a reflowable HTML5 document (Content +
/// CSS projection, no PSM/PPS geometry).
pub fn render_html_reflowable(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<&str>,
) -> Result<String> {
    Session::new(flavor_dir, options_json)?.render_html_reflowable(xml)
}

/// Packages the flavor pipeline as a reflowable EPUB 3 (Content + CSS
/// projection, no PSM/PPS geometry).
pub fn render_epub_reflowable(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<&str>,
) -> Result<Vec<u8>> {
    Session::new(flavor_dir, options_json)?.render_epub_reflowable(xml)
}

/// Renders the Web Publication manifest JSON for the flavor pipeline.
pub fn render_webpub(xml: &str, flavor_dir: &str, options_json: Option<&str>) -> Result<String> {
    Session::new(flavor_dir, options_json)?.render_webpub(xml)
}

/// Streaming layout session over the JSON-level interface.
///
/// Input is canonical JSON Lines `FlowEvent` records (`arrolio.layout_stream`
/// v1); `feed` returns canonical JSON Lines `PageEvent` records emitted as a
/// result, `finish` flushes trailing input and returns remaining events, and
/// `pdf` returns the finalized PDF bytes.
pub struct LayoutStreamSession {
    layout: StreamLayout,
    emitted: usize,
    finished: bool,
    pdf: Option<Vec<u8>>,
}

impl LayoutStreamSession {
    /// Opens a stream session for a flavor and call options.
    pub fn new(flavor_dir: &str, options_json: Option<&str>) -> Result<Self> {
        let options = parse_options(options_json)?;
        let pipeline = options.pipeline(flavor_dir)?;
        let rules = LayoutRules::new(pipeline)
            .with_metadata(options.metadata.clone())
            .with_conformance(options.conformance);
        Ok(Self {
            layout: StreamLayout::new(Arc::new(rules)),
            emitted: 0,
            finished: false,
            pdf: None,
        })
    }

    /// Feeds a chunk of JSON Lines input (arbitrary byte/UTF-8 boundaries
    /// are accepted) and returns the canonical PageEvent lines emitted.
    pub fn feed(&mut self, chunk: &str) -> Result<String> {
        if self.finished {
            return Err(ModelError::Stream(
                "stream session is already finished".to_string(),
            ));
        }
        self.layout.push_bytes(chunk.as_bytes())?;
        self.drain_new_events()
    }

    /// Flushes trailing input, finalizes the PDF and returns the remaining
    /// canonical PageEvent lines (ending with `stream.end`).
    pub fn finish(&mut self) -> Result<String> {
        if self.finished {
            return Ok(String::new());
        }
        let before = self.emitted;
        let output = self.layout.finish()?;
        let lines = self.event_lines(before)?;
        self.emitted = self.layout.events().len();
        self.pdf = Some(output.pdf);
        self.finished = true;
        Ok(lines)
    }

    /// Finalized PDF bytes; fails until [`Self::finish`] succeeded.
    pub fn pdf(&self) -> Result<Vec<u8>> {
        self.pdf
            .clone()
            .ok_or_else(|| ModelError::Stream("stream session is not finished".to_string()))
    }

    /// Whether [`Self::finish`] completed.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    fn drain_new_events(&mut self) -> Result<String> {
        let before = self.emitted;
        let lines = self.event_lines(before)?;
        self.emitted = self.layout.events().len();
        Ok(lines)
    }

    fn event_lines(&self, from: usize) -> Result<String> {
        let mut lines = String::new();
        for event in self.layout.events().iter().skip(from) {
            lines.push_str(&event.to_canonical_line()?);
        }
        Ok(lines)
    }
}

/// Parses an IDML package into a canonical JSON `FrameDocument`.
pub fn idml_frame_json(bytes: &[u8]) -> Result<String> {
    let parsed = crate::idml_frame::parse_idml_frame(bytes)?;
    let mut text = crate::canonical::canonical_json(&parsed.frame_document)?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

/// Options decoded for the pure-Rust FO → PDF entry point.
#[derive(Debug, Clone, Default)]
pub struct FoPdfCallOptions {
    pub base_dir: Option<String>,
    pub font_dirs: Vec<String>,
    pub font_paths: std::collections::BTreeMap<String, String>,
    pub page_master: Option<String>,
    pub metadata: Metadata,
    pub profile: Option<String>,
    pub icc_profile_path: Option<String>,
    pub output_condition: Option<String>,
    pub metadata_date: Option<String>,
    pub emit_layout_stream: bool,
}

fn string_array_option(key: &str, value: &Value) -> Result<Vec<String>> {
    value
        .as_array()
        .ok_or_else(|| option_error(format!("option `{key}` must be an array")))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| option_error(format!("option `{key}` entries must be strings")))
        })
        .collect()
}

fn string_map_option(
    key: &str,
    value: &Value,
) -> Result<std::collections::BTreeMap<String, String>> {
    let object = value
        .as_object()
        .ok_or_else(|| option_error(format!("option `{key}` must be an object")))?;
    object
        .iter()
        .map(|(name, path)| {
            path.as_str()
                .map(|path| (name.clone(), path.to_string()))
                .ok_or_else(|| option_error(format!("option `{key}` values must be strings")))
        })
        .collect()
}

/// Decodes options JSON for the FO → PDF entry point.
pub fn parse_fo_pdf_options(options_json: Option<&str>) -> Result<FoPdfCallOptions> {
    let mut options = FoPdfCallOptions::default();
    let text = match options_json.map(str::trim) {
        None | Some("") | Some("null") => return Ok(options),
        Some(text) => text,
    };
    let value: Value = serde_json::from_str(text)?;
    let object = value
        .as_object()
        .ok_or_else(|| option_error("options must be a JSON object"))?;
    for (key, value) in object {
        match key.as_str() {
            "base_dir" => options.base_dir = Some(string_option(key, value)?),
            "font_dirs" => options.font_dirs = string_array_option(key, value)?,
            "font_paths" => options.font_paths = string_map_option(key, value)?,
            "page_master" => options.page_master = Some(string_option(key, value)?),
            "metadata" => options.metadata = metadata_option(value)?,
            "profile" => options.profile = Some(string_option(key, value)?),
            "icc_profile_path" => options.icc_profile_path = Some(string_option(key, value)?),
            "output_condition" => options.output_condition = Some(string_option(key, value)?),
            "metadata_date" => options.metadata_date = Some(string_option(key, value)?),
            "emit_layout_stream" => {
                options.emit_layout_stream = value
                    .as_bool()
                    .ok_or_else(|| option_error("option `emit_layout_stream` must be a boolean"))?;
            }
            other => {
                return Err(option_error(format!("unknown option `{other}`")));
            }
        }
    }
    Ok(options)
}

fn fo_pdf_options(options: &FoPdfCallOptions) -> Result<crate::fo_pdf::FoRenderOptions> {
    let mut metadata = crate::render_pdf::DocumentMetadata::default();
    for (key, value) in &options.metadata {
        let Value::String(text) = value else {
            continue;
        };
        match key.as_str() {
            "title" => metadata.title = Some(text.clone()),
            "author" => metadata.author = Some(text.clone()),
            "producer" => metadata.producer = Some(text.clone()),
            "creator" | "creator_tool" => metadata.creator_tool = Some(text.clone()),
            "created" | "created_at" => metadata.created_at = Some(text.clone()),
            "modified" | "modified_at" => metadata.modified_at = Some(text.clone()),
            "lang" | "language" => metadata.lang = Some(text.clone()),
            _ => {}
        }
    }
    let profile = match &options.profile {
        Some(name) => crate::fo_pdf::FoOutputProfile::from_name(name)?,
        None => crate::fo_pdf::FoOutputProfile::Pdf,
    };
    let icc_profile = options
        .icc_profile_path
        .as_ref()
        .map(|path| {
            std::fs::read(path).map_err(|error| {
                ModelError::Validation(format!("cannot read ICC profile {path}: {error}"))
            })
        })
        .transpose()?;
    Ok(crate::fo_pdf::FoRenderOptions {
        base_dir: options.base_dir.as_ref().map(std::path::PathBuf::from),
        font_dirs: options
            .font_dirs
            .iter()
            .map(std::path::PathBuf::from)
            .collect(),
        font_paths: options.font_paths.clone(),
        page_master: options.page_master.clone(),
        metadata,
        profile,
        icc_profile,
        output_condition: options.output_condition.clone(),
        metadata_date: options.metadata_date.clone(),
        emit_layout_stream: options.emit_layout_stream,
        ..crate::fo_pdf::FoRenderOptions::default()
    })
}

/// Renders XSL-FO 1.1 XML directly to PDF bytes (no JVM).
pub fn render_fo_pdf(fo_xml: &str, options_json: Option<&str>) -> Result<Vec<u8>> {
    let options = parse_fo_pdf_options(options_json)?;
    let render_options = fo_pdf_options(&options)?;
    Ok(crate::fo_pdf::render_pdf(fo_xml, &render_options)?.bytes)
}

/// Renders XSL-FO 1.1 XML and returns a canonical JSON summary with the PDF
/// digest, page count, typed diagnostics and optional layout-stream JSONL.
pub fn render_fo_pdf_report(fo_xml: &str, options_json: Option<&str>) -> Result<String> {
    let options = parse_fo_pdf_options(options_json)?;
    let render_options = fo_pdf_options(&options)?;
    let report = crate::fo_pdf::render_pdf(fo_xml, &render_options)?;
    let pdf_digest = crate::provenance::sha256_hex(&report.bytes);
    let diagnostics: Value = serde_json::from_str(&facade::diagnostics_json(&report.diagnostics)?)?;
    let summary = serde_json::json!({
        "pdf_sha256": pdf_digest,
        "pages": report.psm.pages.len(),
        "profile": render_options.profile.name(),
        "diagnostics": diagnostics,
        "layout_stream": report.layout_stream_jsonl,
    });
    let mut text = crate::canonical::canonical_json(&summary)?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

/// Exports a canonical JSON `FrameDocument` as a deterministic IDML package.
pub fn idml_frame_export(frame_json: &str) -> Result<Vec<u8>> {
    let document = crate::frame_document::FrameDocument::from_json(frame_json)?;
    crate::idml_frame::to_idml_frame(&document)
}

/// Renders an IDML package through the frame layout pipeline to PDF bytes.
pub fn idml_frame_pdf(bytes: &[u8]) -> Result<Vec<u8>> {
    Ok(crate::idml_frame::render_idml_frame_pdf(bytes)?.bytes)
}

/// Returns the canonical frame document JSON and IDML package bytes.
pub fn idml_frame_roundtrip(frame_json: &str) -> Result<String> {
    let package = idml_frame_export(frame_json)?;
    idml_frame_json(&package)
}

#[cfg(not(target_arch = "wasm32"))]
fn xslt_params(params_json: Option<&str>) -> Result<std::collections::BTreeMap<String, String>> {
    let text = match params_json.map(str::trim) {
        None | Some("") | Some("null") => return Ok(std::collections::BTreeMap::new()),
        Some(text) => text,
    };
    let value: Value = serde_json::from_str(text)?;
    let object = value
        .as_object()
        .ok_or_else(|| option_error("XSLT params must be a JSON object"))?;
    object
        .iter()
        .map(|(name, value)| {
            value
                .as_str()
                .map(|value| (name.clone(), value.to_string()))
                .ok_or_else(|| option_error("XSLT parameter values must be strings"))
        })
        .collect()
}

/// Transforms XML with an XSLT stylesheet via moxml/leptris (no JVM).
#[cfg(not(target_arch = "wasm32"))]
pub fn xslt_transform(xml: &str, stylesheet: &str, params_json: Option<&str>) -> Result<String> {
    let params = xslt_params(params_json)?;
    Ok(crate::xslt::transform(xml, stylesheet, &params)?.output)
}

/// Transforms XML through XSLT -> XSL-FO and renders PDF bytes.
#[cfg(not(target_arch = "wasm32"))]
pub fn render_xslt_pdf(
    xml: &str,
    stylesheet: &str,
    params_json: Option<&str>,
    options_json: Option<&str>,
) -> Result<Vec<u8>> {
    let params = xslt_params(params_json)?;
    let options = parse_fo_pdf_options(options_json)?;
    let render_options = fo_pdf_options(&options)?;
    Ok(crate::xslt::render_xslt_pdf_report(xml, stylesheet, &params, &render_options)?.bytes)
}

/// Transforms XML through XSLT -> FO -> PDF and returns a canonical summary.
#[cfg(not(target_arch = "wasm32"))]
pub fn render_xslt_pdf_report(
    xml: &str,
    stylesheet: &str,
    params_json: Option<&str>,
    options_json: Option<&str>,
) -> Result<String> {
    let params = xslt_params(params_json)?;
    let options = parse_fo_pdf_options(options_json)?;
    let render_options = fo_pdf_options(&options)?;
    let report = crate::xslt::render_xslt_pdf_report(xml, stylesheet, &params, &render_options)?;
    let pdf_digest = crate::provenance::sha256_hex(&report.bytes);
    let diagnostics: Value = serde_json::from_str(&facade::diagnostics_json(&report.diagnostics)?)?;
    let summary = serde_json::json!({
        "pdf_sha256": pdf_digest,
        "pages": report.psm.pages.len(),
        "profile": render_options.profile.name(),
        "diagnostics": diagnostics,
        "layout_stream": report.layout_stream_jsonl,
    });
    let mut text = crate::canonical::canonical_json(&summary)?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

/// Runs a streaming layout session from JSON Lines events and returns the
/// canonical PageEvent JSON Lines (one event per line).
pub fn layout_stream_events(
    events_jsonl: &str,
    flavor_dir: &str,
    options_json: Option<&str>,
) -> Result<String> {
    let mut session = LayoutStreamSession::new(flavor_dir, options_json)?;
    let mut output = session.feed(events_jsonl)?;
    output.push_str(&session.finish()?);
    Ok(output)
}

/// Runs a streaming layout session from JSON Lines events and returns the
/// finalized PDF bytes.
pub fn layout_stream_pdf(
    events_jsonl: &str,
    flavor_dir: &str,
    options_json: Option<&str>,
) -> Result<Vec<u8>> {
    let mut session = LayoutStreamSession::new(flavor_dir, options_json)?;
    session.feed(events_jsonl)?;
    session.finish()?;
    session.pdf()
}

/// Compiles a CSS Paged Media stylesheet and returns a deterministic JSON
/// document `{ "layout_spec": <layoutspec.json>, "diagnostics": <diagnostics.json> }`.
pub fn compile_css(css: &str) -> Result<String> {
    let compiled = crate::css::compile(css);
    let layout_spec: Value =
        serde_json::from_str(&facade::layoutspec_json(&compiled.layout_spec)?)?;
    let diagnostics: Value =
        serde_json::from_str(&facade::diagnostics_json(&compiled.diagnostics)?)?;
    let envelope = serde_json::json!({
        "layout_spec": layout_spec,
        "diagnostics": diagnostics,
    });
    let mut text = crate::canonical::canonical_json(&envelope)?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

/// Validates a JSON model document envelope and body.
///
/// Returns a JSON object `{ "schema", "schema_version", "kind" }` where
/// `kind` is the documented model kind (`content`, `layoutspec`, `psm`,
/// `pps`, `diagnostics`).
pub fn validate_json(text: &str) -> Result<String> {
    let document = facade::validate_json(text)?;
    let kind = match document.model() {
        facade::ModelDocument::Content(_) => "content",
        facade::ModelDocument::LayoutSpec(_) => "layoutspec",
        facade::ModelDocument::Psm(_) => "psm",
        facade::ModelDocument::Pps(_) => "pps",
        facade::ModelDocument::Diagnostics(_) => "diagnostics",
    };
    let summary = serde_json::json!({
        "schema": document.schema(),
        "schema_version": document.schema_version(),
        "kind": kind,
    });
    Ok(format!("{summary}\n"))
}

/// Returns the keyword of the leading model-language dialect (`psm`, `pps`
/// or `layoutspec`).
pub fn detect_dialect(input: &str) -> Result<String> {
    Ok(facade::detect_dialect(input)?.keyword().to_string())
}

/// Parses a model-language document and prints its canonical projection.
pub fn format_model_language(input: &str) -> Result<String> {
    facade::format_model_language(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_options_defaults_and_values() {
        assert!(parse_options(None).unwrap().input_path.is_none());
        let options = parse_options(Some("")).unwrap();
        assert!(!options.strict);

        let options = parse_options(Some(
            r#"{
                "input_path": "/tmp/doc.xml",
                "extra_image_dirs": ["/tmp/images", "/srv/img"],
                "logo_path": "/tmp/logo.png",
                "strict": true,
                "max_passes": 7,
                "metadata": {"title": "Sample", "lang": "en"},
                "conformance": "pdfa-4f"
            }"#,
        ))
        .unwrap();
        assert_eq!(options.input_path.as_deref(), Some("/tmp/doc.xml"));
        assert_eq!(
            options.extra_image_dirs,
            vec!["/tmp/images".to_string(), "/srv/img".to_string()]
        );
        assert_eq!(options.logo_path.as_deref(), Some("/tmp/logo.png"));
        assert!(options.strict);
        assert_eq!(options.max_passes, Some(7));
        assert_eq!(
            options.metadata.get("title"),
            Some(&Value::String("Sample".to_string()))
        );
        assert!(matches!(options.conformance, PdfConformance::PdfA4f));
    }

    #[test]
    fn parse_options_rejects_bad_input() {
        assert!(parse_options(Some("not json")).is_err());
        assert!(parse_options(Some("[]")).is_err());
        assert!(parse_options(Some(r#"{"unknown": 1}"#)).is_err());
        assert!(parse_options(Some(r#"{"strict": "yes"}"#)).is_err());
        assert!(parse_options(Some(r#"{"max_passes": 0}"#)).is_err());
        assert!(parse_options(Some(r#"{"conformance": "pdfx"}"#)).is_err());
        assert!(parse_options(Some(r#"{"metadata": [1, 2]}"#)).is_err());
    }

    #[test]
    fn metadata_accepts_json_strings() {
        let options = parse_options(Some(r#"{"metadata": "{\"lang\": \"en\"}"}"#)).unwrap();
        assert_eq!(
            options.metadata.get("lang"),
            Some(&Value::String("en".to_string()))
        );
    }

    #[test]
    fn version_is_non_empty() {
        assert!(!version().is_empty());
    }

    #[test]
    fn validate_json_reports_schema_and_kind() {
        let content = r#"{
            "schema": "arrolio.content",
            "schema_version": "0.1.0",
            "meta": {"id": "doc-1"},
            "body": []
        }"#;
        let summary = validate_json(content).unwrap();
        let value: Value = serde_json::from_str(&summary).unwrap();
        assert_eq!(value["schema"], "arrolio.content");
        assert_eq!(value["kind"], "content");
    }

    #[test]
    fn session_uses_in_memory_flavor_sources() {
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let flavor_dir = fixtures.join("flavors/sample");
        let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap();
        let options = serde_json::json!({
            "flavor": {
                "name": "sample",
                "layout_spec": read(flavor_dir.join("layout_spec.yml")),
                "adapter_rules": read(flavor_dir.join("adapter_rules.yml")),
                "flow_rules": read(flavor_dir.join("flow_rules.yml")),
            }
        });
        let session = Session::new("", Some(&options.to_string())).unwrap();
        let xml = read(fixtures.join("sample.xml"));
        let layout = session.layout_json(&xml).unwrap();
        assert!(layout.contains("\"schema\": \"arrolio.psm\""));
        let pdf = session.render_pdf(&xml).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
    }

    #[test]
    fn detect_dialect_returns_keyword() {
        assert_eq!(detect_dialect("psm\n").unwrap(), "psm");
        assert_eq!(detect_dialect("  # note\npps\n").unwrap(), "pps");
        assert!(detect_dialect("nope").is_err());
    }

    #[test]
    fn compile_css_returns_layout_spec_and_diagnostics() {
        let css = "@page { size: A4; margin: 20mm; } p { font-size: 11pt; }";
        let first = compile_css(css).unwrap();
        let value: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(value["layout_spec"]["schema"], "arrolio.layoutspec");
        assert!(value["layout_spec"]["page_masters"].get("body").is_some());
        assert!(value["layout_spec"]["styles"]["p"].is_object());
        assert_eq!(
            value["diagnostics"]["diagnostics"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        assert_eq!(first, compile_css(css).unwrap());

        let bad = compile_css("p { background: red; }").unwrap();
        let bad_value: Value = serde_json::from_str(&bad).unwrap();
        assert!(!bad_value["diagnostics"]["diagnostics"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn session_renders_reflowable_html_epub_and_webpub() {
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let flavor_dir = fixtures.join("flavors/sample");
        let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap();
        let options = serde_json::json!({
            "flavor": {
                "name": "sample",
                "layout_spec": read(flavor_dir.join("layout_spec.yml")),
                "adapter_rules": read(flavor_dir.join("adapter_rules.yml")),
                "flow_rules": read(flavor_dir.join("flow_rules.yml")),
            }
        });
        let session = Session::new("", Some(&options.to_string())).unwrap();
        let xml = read(fixtures.join("sample.xml"));

        let html = session.render_html_reflowable(&xml).unwrap();
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(!html.contains("position: absolute"));

        let epub = session.render_epub_reflowable(&xml).unwrap();
        assert!(epub.starts_with(b"PK"));

        let manifest = session.render_webpub(&xml).unwrap();
        let value: Value = serde_json::from_str(&manifest).unwrap();
        assert_eq!(value["readingOrder"][0]["href"], "content.xhtml");

        assert_eq!(
            render_webpub(&xml, "", Some(&options.to_string())).unwrap(),
            manifest
        );
    }
}
