//! WebAssembly bindings for the Arrolio engine (wasm-bindgen).
//!
//! Exports the JSON-level interface under snake_case names
//! (`layout_json`, `pps_json`, `render_pdf`, ...). The bare `arrolio` npm
//! package bundles these functions with its TypeScript wrapper.

use wasm_bindgen::prelude::*;

use crate::ffi;

fn js_error(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&error.to_string())
}

/// Installs the panic hook so Rust panics surface as readable JS errors.
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

/// Engine crate version.
#[wasm_bindgen]
pub fn version() -> String {
    ffi::version().to_string()
}

/// Runs the flavor pipeline and returns the canonical `layout.json` (PSM)
/// artifact.
#[wasm_bindgen]
pub fn layout_json(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::layout_json(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Runs the flavor pipeline and returns the canonical PPS artifact.
#[wasm_bindgen]
pub fn pps_json(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::pps_json(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Runs the flavor pipeline and returns the canonical `diagnostics.json`
/// artifact.
#[wasm_bindgen]
pub fn diagnostics_json(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::diagnostics_json(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Converts flavor XML into the `Content` model and returns the canonical
/// `content.json` artifact.
#[wasm_bindgen]
pub fn content_json(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::content_json(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Renders flavor XML to multi-page PDF bytes.
#[wasm_bindgen]
pub fn render_pdf(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<Vec<u8>, JsValue> {
    ffi::render_pdf(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Renders the PPS pages as SVG preview documents.
#[wasm_bindgen]
pub fn render_svg_pages(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<Vec<String>, JsValue> {
    ffi::render_svg_pages(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Renders the flavor pipeline as a fixed-layout HTML5 document.
#[wasm_bindgen]
pub fn render_html(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::render_html(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Packages the flavor pipeline as a fixed-layout EPUB 3.
#[wasm_bindgen]
pub fn render_epub(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<Vec<u8>, JsValue> {
    ffi::render_epub(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Renders the flavor pipeline as a reflowable HTML5 document.
#[wasm_bindgen]
pub fn render_html_reflowable(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::render_html_reflowable(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Packages the flavor pipeline as a reflowable EPUB 3.
#[wasm_bindgen]
pub fn render_epub_reflowable(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<Vec<u8>, JsValue> {
    ffi::render_epub_reflowable(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Renders the Web Publication manifest JSON for the flavor pipeline.
#[wasm_bindgen]
pub fn render_webpub(
    xml: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::render_webpub(xml, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Compiles a CSS Paged Media stylesheet; returns `{ layout_spec, diagnostics }` JSON.
#[wasm_bindgen]
pub fn compile_css(css: &str) -> Result<String, JsValue> {
    ffi::compile_css(css).map_err(js_error)
}

/// Validates a JSON model document envelope and body.
#[wasm_bindgen]
pub fn validate_json(text: &str) -> Result<String, JsValue> {
    ffi::validate_json(text).map_err(js_error)
}

/// Returns the keyword of the leading model-language dialect.
#[wasm_bindgen]
pub fn detect_dialect(input: &str) -> Result<String, JsValue> {
    ffi::detect_dialect(input).map_err(js_error)
}

/// Parses a model-language document and prints its canonical projection.
#[wasm_bindgen]
pub fn format_model_language(input: &str) -> Result<String, JsValue> {
    ffi::format_model_language(input).map_err(js_error)
}

/// Parses an IDML package into canonical frame document JSON.
#[wasm_bindgen]
pub fn idml_frame_json(bytes: &[u8]) -> Result<String, JsValue> {
    ffi::idml_frame_json(bytes).map_err(js_error)
}

/// Exports canonical frame document JSON as deterministic IDML bytes.
#[wasm_bindgen]
pub fn idml_frame_export(frame_json: &str) -> Result<Vec<u8>, JsValue> {
    ffi::idml_frame_export(frame_json).map_err(js_error)
}

/// Renders an IDML package through the frame layout pipeline to PDF.
#[wasm_bindgen]
pub fn idml_frame_pdf(bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
    ffi::idml_frame_pdf(bytes).map_err(js_error)
}

/// Round-trips frame document JSON through IDML and returns canonical JSON.
#[wasm_bindgen]
pub fn idml_frame_roundtrip(frame_json: &str) -> Result<String, JsValue> {
    ffi::idml_frame_roundtrip(frame_json).map_err(js_error)
}

/// Renders XSL-FO 1.1 XML directly to PDF bytes.
#[wasm_bindgen]
pub fn render_fo_pdf(fo_xml: &str, options_json: Option<String>) -> Result<Vec<u8>, JsValue> {
    ffi::render_fo_pdf(fo_xml, options_json.as_deref()).map_err(js_error)
}

/// Renders XSL-FO 1.1 XML and returns a canonical JSON summary with the PDF
/// digest, page count, diagnostics and optional layout-stream JSONL.
#[wasm_bindgen]
pub fn render_fo_pdf_report(fo_xml: &str, options_json: Option<String>) -> Result<String, JsValue> {
    ffi::render_fo_pdf_report(fo_xml, options_json.as_deref()).map_err(js_error)
}

/// Transforms XML with an XSLT stylesheet (params JSON is an optional
/// string-valued JSON object) and returns the XSL-FO output.
#[wasm_bindgen]
pub fn xslt_transform(
    xml: &str,
    stylesheet: &str,
    params_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::xslt_transform(xml, stylesheet, params_json.as_deref()).map_err(js_error)
}

/// Transforms XML through XSLT -> XSL-FO -> PDF and returns PDF bytes.
#[wasm_bindgen]
pub fn render_xslt_pdf(
    xml: &str,
    stylesheet: &str,
    params_json: Option<String>,
    options_json: Option<String>,
) -> Result<Vec<u8>, JsValue> {
    ffi::render_xslt_pdf(
        xml,
        stylesheet,
        params_json.as_deref(),
        options_json.as_deref(),
    )
    .map_err(js_error)
}

/// Transforms XML through XSLT -> FO -> PDF and returns the canonical JSON
/// report (digest, page count, profile, diagnostics, optional layout stream).
#[wasm_bindgen]
pub fn render_xslt_pdf_report(
    xml: &str,
    stylesheet: &str,
    params_json: Option<String>,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::render_xslt_pdf_report(
        xml,
        stylesheet,
        params_json.as_deref(),
        options_json.as_deref(),
    )
    .map_err(js_error)
}

#[wasm_bindgen]
pub fn layout_stream_events(
    events_jsonl: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    ffi::layout_stream_events(events_jsonl, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Runs a streaming layout session from JSON Lines events and returns the
/// finalized PDF bytes.
#[wasm_bindgen]
pub fn layout_stream_pdf(
    events_jsonl: &str,
    flavor_dir: &str,
    options_json: Option<String>,
) -> Result<Vec<u8>, JsValue> {
    ffi::layout_stream_pdf(events_jsonl, flavor_dir, options_json.as_deref()).map_err(js_error)
}

/// Incremental streaming layout session (`arrolio.layout_stream` v1).
#[wasm_bindgen]
pub struct LayoutStreamSession {
    inner: ffi::LayoutStreamSession,
}

#[wasm_bindgen]
impl LayoutStreamSession {
    /// Opens a session for a flavor directory and optional call options.
    #[wasm_bindgen(constructor)]
    pub fn new(
        flavor_dir: &str,
        options_json: Option<String>,
    ) -> Result<LayoutStreamSession, JsValue> {
        ffi::LayoutStreamSession::new(flavor_dir, options_json.as_deref())
            .map(|inner| LayoutStreamSession { inner })
            .map_err(js_error)
    }

    /// Feeds a chunk of JSON Lines events; returns newly emitted PageEvent lines.
    pub fn feed(&mut self, chunk: &str) -> Result<String, JsValue> {
        self.inner.feed(chunk).map_err(js_error)
    }

    /// Flushes trailing input and returns remaining PageEvent lines.
    pub fn finish(&mut self) -> Result<String, JsValue> {
        self.inner.finish().map_err(js_error)
    }

    /// Returns the finalized PDF bytes after `finish`.
    pub fn pdf(&self) -> Result<Vec<u8>, JsValue> {
        self.inner.pdf().map_err(js_error)
    }

    /// Whether `finish` completed.
    pub fn is_finished(&self) -> bool {
        self.inner.is_finished()
    }
}
