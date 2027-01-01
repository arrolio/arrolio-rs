//! Ruby bindings for the Arrolio engine (magnus / rb-sys).
//!
//! [`init`] defines the `Arrolio::Native` module on the Ruby VM. The raw
//! module functions are prefixed with `_` and take the options as a JSON
//! string so every binding shares one option vocabulary; the Ruby loader
//! (`arrolio/native.rb` in the gem) wraps them with option hashes and the
//! pure-Ruby fallback.
//!
//! The `#[magnus::init]` entry point lives in the gem's `ext/arrolio_native`
//! crate (it needs `unsafe` FFI glue and this crate is `forbid(unsafe_code)`).

use magnus::{function, prelude::*, Error, RArray, RString, Ruby};

use crate::ffi;

fn ruby() -> Ruby {
    Ruby::get().expect("arrolio native called outside a Ruby thread")
}

fn runtime_error(error: impl std::fmt::Display) -> Error {
    Error::new(ruby().exception_runtime_error(), error.to_string())
}

fn version() -> String {
    ffi::version().to_string()
}

fn layout_json(
    xml: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<String, Error> {
    ffi::layout_json(&xml, &flavor_dir, options_json.as_deref()).map_err(runtime_error)
}

fn pps_json(
    xml: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<String, Error> {
    ffi::pps_json(&xml, &flavor_dir, options_json.as_deref()).map_err(runtime_error)
}

fn diagnostics_json(
    xml: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<String, Error> {
    ffi::diagnostics_json(&xml, &flavor_dir, options_json.as_deref()).map_err(runtime_error)
}

fn content_json(
    xml: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<String, Error> {
    ffi::content_json(&xml, &flavor_dir, options_json.as_deref()).map_err(runtime_error)
}

fn render_pdf(
    xml: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<RString, Error> {
    let bytes =
        ffi::render_pdf(&xml, &flavor_dir, options_json.as_deref()).map_err(runtime_error)?;
    Ok(ruby().str_from_slice(&bytes))
}

fn render_svg_pages(
    xml: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<RArray, Error> {
    let pages =
        ffi::render_svg_pages(&xml, &flavor_dir, options_json.as_deref()).map_err(runtime_error)?;
    Ok(ruby().ary_from_vec(pages))
}

fn render_html(
    xml: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<String, Error> {
    ffi::render_html(&xml, &flavor_dir, options_json.as_deref()).map_err(runtime_error)
}

fn render_epub(
    xml: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<RString, Error> {
    let bytes =
        ffi::render_epub(&xml, &flavor_dir, options_json.as_deref()).map_err(runtime_error)?;
    Ok(ruby().str_from_slice(&bytes))
}

fn idml_frame_json(bytes: Vec<u8>) -> Result<String, Error> {
    ffi::idml_frame_json(&bytes).map_err(runtime_error)
}

fn idml_frame_export(frame_json: String) -> Result<RString, Error> {
    let bytes = ffi::idml_frame_export(&frame_json).map_err(runtime_error)?;
    Ok(ruby().str_from_slice(&bytes))
}

fn idml_frame_pdf(bytes: Vec<u8>) -> Result<RString, Error> {
    let output = ffi::idml_frame_pdf(&bytes).map_err(runtime_error)?;
    Ok(ruby().str_from_slice(&output))
}

fn idml_frame_roundtrip(frame_json: String) -> Result<String, Error> {
    ffi::idml_frame_roundtrip(&frame_json).map_err(runtime_error)
}

fn xslt_transform(
    xml: String,
    stylesheet: String,
    params_json: Option<String>,
) -> Result<String, Error> {
    ffi::xslt_transform(&xml, &stylesheet, params_json.as_deref()).map_err(runtime_error)
}

fn render_xslt_pdf(
    xml: String,
    stylesheet: String,
    params_json: Option<String>,
    options_json: Option<String>,
) -> Result<RString, Error> {
    let bytes = ffi::render_xslt_pdf(
        &xml,
        &stylesheet,
        params_json.as_deref(),
        options_json.as_deref(),
    )
    .map_err(runtime_error)?;
    Ok(ruby().str_from_slice(&bytes))
}

fn render_xslt_pdf_report(
    xml: String,
    stylesheet: String,
    params_json: Option<String>,
    options_json: Option<String>,
) -> Result<String, Error> {
    ffi::render_xslt_pdf_report(
        &xml,
        &stylesheet,
        params_json.as_deref(),
        options_json.as_deref(),
    )
    .map_err(runtime_error)
}

fn render_fo_pdf(fo_xml: String, options_json: Option<String>) -> Result<RString, Error> {
    let bytes = ffi::render_fo_pdf(&fo_xml, options_json.as_deref()).map_err(runtime_error)?;
    Ok(ruby().str_from_slice(&bytes))
}

fn render_fo_pdf_report(fo_xml: String, options_json: Option<String>) -> Result<String, Error> {
    ffi::render_fo_pdf_report(&fo_xml, options_json.as_deref()).map_err(runtime_error)
}

fn layout_stream_events(
    events_jsonl: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<String, Error> {
    ffi::layout_stream_events(&events_jsonl, &flavor_dir, options_json.as_deref())
        .map_err(runtime_error)
}

fn layout_stream_pdf(
    events_jsonl: String,
    flavor_dir: String,
    options_json: Option<String>,
) -> Result<RString, Error> {
    let bytes = ffi::layout_stream_pdf(&events_jsonl, &flavor_dir, options_json.as_deref())
        .map_err(runtime_error)?;
    Ok(ruby().str_from_slice(&bytes))
}

fn validate_json(text: String) -> Result<String, Error> {
    ffi::validate_json(&text).map_err(runtime_error)
}

fn detect_dialect(input: String) -> Result<String, Error> {
    ffi::detect_dialect(&input).map_err(runtime_error)
}

fn format_model_language(input: String) -> Result<String, Error> {
    ffi::format_model_language(&input).map_err(runtime_error)
}

/// Defines the `Arrolio::Native` module and its raw module functions.
///
/// # Errors
///
/// Returns a magnus error when any module definition fails (for example a
/// frozen or conflicting constant).
pub fn init(ruby: &Ruby) -> Result<(), Error> {
    let module = ruby.define_module("Arrolio")?;
    let native = module.define_module("Native")?;
    native.define_module_function("_version", function!(version, 0))?;
    native.define_module_function("_layout_json", function!(layout_json, 3))?;
    native.define_module_function("_pps_json", function!(pps_json, 3))?;
    native.define_module_function("_diagnostics_json", function!(diagnostics_json, 3))?;
    native.define_module_function("_content_json", function!(content_json, 3))?;
    native.define_module_function("_render_pdf", function!(render_pdf, 3))?;
    native.define_module_function("_render_svg_pages", function!(render_svg_pages, 3))?;
    native.define_module_function("_render_html", function!(render_html, 3))?;
    native.define_module_function("_render_epub", function!(render_epub, 3))?;
    native.define_module_function("_idml_frame_json", function!(idml_frame_json, 1))?;
    native.define_module_function("_idml_frame_export", function!(idml_frame_export, 1))?;
    native.define_module_function("_idml_frame_pdf", function!(idml_frame_pdf, 1))?;
    native.define_module_function("_idml_frame_roundtrip", function!(idml_frame_roundtrip, 1))?;
    native.define_module_function("_xslt_transform", function!(xslt_transform, 3))?;
    native.define_module_function("_render_xslt_pdf", function!(render_xslt_pdf, 4))?;
    native.define_module_function(
        "_render_xslt_pdf_report",
        function!(render_xslt_pdf_report, 4),
    )?;
    native.define_module_function("_render_fo_pdf", function!(render_fo_pdf, 2))?;
    native.define_module_function("_render_fo_pdf_report", function!(render_fo_pdf_report, 2))?;
    native.define_module_function("_layout_stream_events", function!(layout_stream_events, 3))?;
    native.define_module_function("_layout_stream_pdf", function!(layout_stream_pdf, 3))?;
    native.define_module_function("_validate_json", function!(validate_json, 1))?;
    native.define_module_function("_detect_dialect", function!(detect_dialect, 1))?;
    native.define_module_function(
        "_format_model_language",
        function!(format_model_language, 1),
    )?;
    Ok(())
}
