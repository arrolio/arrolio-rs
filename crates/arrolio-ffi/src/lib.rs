//! C-ABI cdylib for the Arrolio paged-media engine.
//!
//! Wraps the safe JSON-level interface in [`arrolio::ffi`] with owned
//! buffers, a thread-local error slot and an opaque pipeline handle. The C
//! contract is documented in `include/arrolio.h`.
//!
//! The crate is the only place in the workspace with `unsafe` FFI glue; the
//! `arrolio` rlib itself stays `#![forbid(unsafe_code)]`.

use std::cell::RefCell;
use std::ffi::{c_char, c_int, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

use arrolio::ffi::{self, Session};

/// ABI version of this C surface (`ARROLIO_FFI_ABI_VERSION` in the header).
pub const ARROLIO_FFI_ABI_VERSION: u32 = 1;

/// Return code for success.
pub const ARROLIO_OK: c_int = 0;
/// Return code for an engine or argument error.
pub const ARROLIO_ERROR: c_int = 1;
/// Return code for an internal panic caught at the FFI boundary.
pub const ARROLIO_ERROR_PANIC: c_int = 2;

/// Owned byte buffer returned across the C ABI.
#[repr(C)]
pub struct ArrolioBuffer {
    /// Buffer bytes; release with [`arrolio_buffer_free`].
    pub data: *mut u8,
    /// Number of bytes in `data` (not NUL-terminated).
    pub len: usize,
}

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::new("").expect("empty CString"));
}

fn set_error(message: &str) {
    let clean: String = message
        .chars()
        .map(|ch| if ch == '\0' { ' ' } else { ch })
        .collect();
    LAST_ERROR.with(|slot| {
        if let Ok(text) = CString::new(clean) {
            *slot.borrow_mut() = text;
        }
    });
}

fn call<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, c_int> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(message)) => {
            set_error(&message);
            Err(ARROLIO_ERROR)
        }
        Err(_) => {
            set_error("internal panic in arrolio-ffi");
            Err(ARROLIO_ERROR_PANIC)
        }
    }
}

unsafe fn c_str<'a>(ptr: *const c_char, name: &str) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err(format!("argument `{name}` is null"));
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|_| format!("argument `{name}` is not valid UTF-8"))
}

unsafe fn c_opt_str<'a>(ptr: *const c_char, name: &str) -> Result<Option<&'a str>, String> {
    if ptr.is_null() {
        Ok(None)
    } else {
        unsafe { c_str(ptr, name) }.map(Some)
    }
}

unsafe fn write_buffer(out: *mut ArrolioBuffer, bytes: Vec<u8>) -> Result<(), String> {
    if out.is_null() {
        return Err("argument `out` is null".to_string());
    }
    let boxed = bytes.into_boxed_slice();
    let len = boxed.len();
    let data = Box::into_raw(boxed) as *mut u8;
    unsafe { *out = ArrolioBuffer { data, len } };
    Ok(())
}

/// Engine crate version (static string; do not free).
#[no_mangle]
pub extern "C" fn arrolio_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// Last error message for the calling thread (valid until the next arrolio
/// call on this thread).
#[no_mangle]
pub extern "C" fn arrolio_last_error() -> *const c_char {
    LAST_ERROR.with(|slot| slot.borrow().as_ptr())
}

/// Releases a buffer returned through [`ArrolioBuffer`].
///
/// # Safety
///
/// `buffer` must be a buffer produced by an `arrolio_*` function and not
/// yet freed.
#[no_mangle]
pub unsafe extern "C" fn arrolio_buffer_free(buffer: ArrolioBuffer) {
    if buffer.data.is_null() {
        return;
    }
    let slice = ptr::slice_from_raw_parts_mut(buffer.data, buffer.len);
    unsafe { drop(Box::from_raw(slice)) };
}

macro_rules! one_shot_json {
    ($(#[$meta:meta])* $name:ident, $body:ident) => {
        $(#[$meta])*
        ///
        /// # Safety
        ///
        /// All pointer arguments must be valid NUL-terminated UTF-8 strings
        /// (`options_json` may be NULL); `out` must be writable.
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            xml: *const c_char,
            flavor_dir: *const c_char,
            options_json: *const c_char,
            out: *mut ArrolioBuffer,
        ) -> c_int {
            match call(|| {
                let xml = unsafe { c_str(xml, "xml") }?;
                let flavor_dir = unsafe { c_str(flavor_dir, "flavor_dir") }?;
                let options_json = unsafe { c_opt_str(options_json, "options_json") }?;
                let bytes: Vec<u8> = ffi::$body(xml, flavor_dir, options_json)
                    .map_err(|error| error.to_string())?
                    .into();
                unsafe { write_buffer(out, bytes) }
            }) {
                Ok(()) => ARROLIO_OK,
                Err(code) => code,
            }
        }
    };
}

one_shot_json!(
    /// Writes the canonical PSM `layout.json` artifact.
    arrolio_layout_json,
    layout_json
);
one_shot_json!(
    /// Writes the canonical PPS artifact.
    arrolio_pps_json,
    pps_json
);
one_shot_json!(
    /// Writes the canonical `diagnostics.json` artifact.
    arrolio_diagnostics_json,
    diagnostics_json
);
one_shot_json!(
    /// Writes the canonical `content.json` artifact.
    arrolio_content_json,
    content_json
);
one_shot_json!(
    /// Writes multi-page PDF document bytes.
    arrolio_render_pdf,
    render_pdf
);
one_shot_json!(
    /// Runs a streaming layout session from JSON Lines events; writes PageEvent JSON Lines.
    arrolio_layout_stream_events,
    layout_stream_events
);
one_shot_json!(
    /// Runs a streaming layout session from JSON Lines events; writes PDF bytes.
    arrolio_layout_stream_pdf,
    layout_stream_pdf
);
one_shot_json!(
    /// Writes a fixed-layout HTML5 document.
    arrolio_render_html,
    render_html
);
one_shot_json!(
    /// Writes fixed-layout EPUB 3 bytes.
    arrolio_render_epub,
    render_epub
);
one_shot_json!(
    /// Writes a reflowable HTML5 document (Content + CSS projection).
    arrolio_render_html_reflowable,
    render_html_reflowable
);
one_shot_json!(
    /// Writes reflowable EPUB 3 bytes (Content + CSS projection).
    arrolio_render_epub_reflowable,
    render_epub_reflowable
);
one_shot_json!(
    /// Writes the Web Publication manifest JSON.
    arrolio_render_webpub,
    render_webpub
);

/// Parses IDML package bytes into a canonical JSON frame document.
///
/// # Safety
///
/// `data` must point to `len` readable bytes and `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_idml_frame_json(
    data: *const u8,
    len: usize,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        if data.is_null() && len != 0 {
            return Err("argument `data` is null".to_string());
        }
        let bytes = if len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(data, len) }
        };
        let text = ffi::idml_frame_json(bytes).map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, text.into_bytes()) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Exports a canonical JSON frame document as deterministic IDML bytes.
///
/// # Safety
///
/// `frame_json` must be a valid NUL-terminated UTF-8 string and `out` must
/// be writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_idml_frame_export(
    frame_json: *const c_char,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        let frame_json = unsafe { c_str(frame_json, "frame_json") }?;
        let bytes = ffi::idml_frame_export(frame_json).map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, bytes) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Renders IDML package bytes through the frame layout pipeline to PDF.
///
/// # Safety
///
/// `data` must point to `len` readable bytes and `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_idml_frame_pdf(
    data: *const u8,
    len: usize,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        if data.is_null() && len != 0 {
            return Err("argument `data` is null".to_string());
        }
        let bytes = if len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(data, len) }
        };
        let pdf = ffi::idml_frame_pdf(bytes).map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, pdf) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Renders XSL-FO 1.1 XML directly to PDF bytes (no JVM).
///
/// # Safety
///
/// `fo_xml` must be a valid NUL-terminated UTF-8 string, `options_json`
/// may be NULL or a NUL-terminated UTF-8 JSON object, and `out` must be
/// writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_render_fo_pdf(
    fo_xml: *const c_char,
    options_json: *const c_char,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        let fo_xml = unsafe { c_str(fo_xml, "fo_xml") }?;
        let options_json = unsafe { c_opt_str(options_json, "options_json") }?;
        let bytes: Vec<u8> =
            ffi::render_fo_pdf(fo_xml, options_json).map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, bytes) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Renders XSL-FO 1.1 XML and writes a canonical JSON summary (PDF digest,
/// page count, diagnostics, optional layout-stream JSONL).
///
/// # Safety
///
/// `fo_xml` must be a valid NUL-terminated UTF-8 string, `options_json`
/// may be NULL or a NUL-terminated UTF-8 JSON object, and `out` must be
/// writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_render_fo_pdf_report(
    fo_xml: *const c_char,
    options_json: *const c_char,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        let fo_xml = unsafe { c_str(fo_xml, "fo_xml") }?;
        let options_json = unsafe { c_opt_str(options_json, "options_json") }?;
        let text =
            ffi::render_fo_pdf_report(fo_xml, options_json).map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, text.into_bytes()) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Transforms XML with an XSLT stylesheet and writes the FO output.
///
/// # Safety
///
/// All string arguments must be valid NUL-terminated UTF-8 strings
/// (`params_json` may be NULL); `out` must be writable.
#[cfg(not(target_arch = "wasm32"))]
#[no_mangle]
pub unsafe extern "C" fn arrolio_xslt_transform(
    xml: *const c_char,
    stylesheet: *const c_char,
    params_json: *const c_char,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        let xml = unsafe { c_str(xml, "xml") }?;
        let stylesheet = unsafe { c_str(stylesheet, "stylesheet") }?;
        let params_json = unsafe { c_opt_str(params_json, "params_json") }?;
        let output =
            ffi::xslt_transform(xml, stylesheet, params_json).map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, output.into_bytes()) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Transforms XML through XSLT -> XSL-FO -> PDF and writes PDF bytes.
///
/// # Safety
///
/// All string arguments must be valid NUL-terminated UTF-8 strings
/// (`params_json`/`options_json` may be NULL); `out` must be writable.
#[cfg(not(target_arch = "wasm32"))]
#[no_mangle]
pub unsafe extern "C" fn arrolio_render_xslt_pdf(
    xml: *const c_char,
    stylesheet: *const c_char,
    params_json: *const c_char,
    options_json: *const c_char,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        let xml = unsafe { c_str(xml, "xml") }?;
        let stylesheet = unsafe { c_str(stylesheet, "stylesheet") }?;
        let params_json = unsafe { c_opt_str(params_json, "params_json") }?;
        let options_json = unsafe { c_opt_str(options_json, "options_json") }?;
        let bytes = ffi::render_xslt_pdf(xml, stylesheet, params_json, options_json)
            .map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, bytes) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Transforms XML through XSLT -> FO -> PDF and writes a canonical JSON summary.
///
/// # Safety
///
/// All string arguments must be valid NUL-terminated UTF-8 strings
/// (`params_json`/`options_json` may be NULL); `out` must be writable.
#[cfg(not(target_arch = "wasm32"))]
#[no_mangle]
pub unsafe extern "C" fn arrolio_render_xslt_pdf_report(
    xml: *const c_char,
    stylesheet: *const c_char,
    params_json: *const c_char,
    options_json: *const c_char,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        let xml = unsafe { c_str(xml, "xml") }?;
        let stylesheet = unsafe { c_str(stylesheet, "stylesheet") }?;
        let params_json = unsafe { c_opt_str(params_json, "params_json") }?;
        let options_json = unsafe { c_opt_str(options_json, "options_json") }?;
        let text = ffi::render_xslt_pdf_report(xml, stylesheet, params_json, options_json)
            .map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, text.into_bytes()) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Writes a JSON array of SVG preview documents, one string per page.
///
/// # Safety
///
/// All pointer arguments must be valid NUL-terminated UTF-8 strings
/// (`options_json` may be NULL); `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_render_svg_pages(
    xml: *const c_char,
    flavor_dir: *const c_char,
    options_json: *const c_char,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        let xml = unsafe { c_str(xml, "xml") }?;
        let flavor_dir = unsafe { c_str(flavor_dir, "flavor_dir") }?;
        let options_json = unsafe { c_opt_str(options_json, "options_json") }?;
        let pages = ffi::render_svg_pages(xml, flavor_dir, options_json)
            .map_err(|error| error.to_string())?;
        let json = serde_json::to_string(&pages).map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, json.into_bytes()) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

macro_rules! one_shot_text {
    ($(#[$meta:meta])* $name:ident, $body:ident) => {
        $(#[$meta])*
        ///
        /// # Safety
        ///
        /// `input` must be a valid NUL-terminated UTF-8 string; `out` must
        /// be writable.
        #[no_mangle]
        pub unsafe extern "C" fn $name(input: *const c_char, out: *mut ArrolioBuffer) -> c_int {
            match call(|| {
                let input = unsafe { c_str(input, "input") }?;
                let bytes: Vec<u8> = ffi::$body(input)
                    .map_err(|error| error.to_string())?
                    .into();
                unsafe { write_buffer(out, bytes) }
            }) {
                Ok(()) => ARROLIO_OK,
                Err(code) => code,
            }
        }
    };
}

one_shot_text!(
    /// Validates a JSON model document; writes `{schema, schema_version, kind}`.
    arrolio_validate_json,
    validate_json
);
one_shot_text!(
    /// Writes the model-language dialect keyword (`psm`, `pps`, `layoutspec`).
    arrolio_detect_dialect,
    detect_dialect
);
one_shot_text!(
    /// Writes the canonical projection of a model-language document.
    arrolio_format_model_language,
    format_model_language
);
one_shot_text!(
    /// Compiles CSS Paged Media; writes `{ layout_spec, diagnostics }` JSON.
    arrolio_compile_css,
    compile_css
);

/// Opaque pipeline handle: a loaded flavor plus decoded call options.
pub struct ArrolioPipeline {
    session: Session,
}

/// Loads the flavor directory once and returns a pipeline handle, or NULL
/// on error (see [`arrolio_last_error`]).
///
/// # Safety
///
/// `flavor_dir` must be a valid NUL-terminated UTF-8 string; `options_json`
/// may be NULL or a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn arrolio_pipeline_new(
    flavor_dir: *const c_char,
    options_json: *const c_char,
) -> *mut ArrolioPipeline {
    match call(|| {
        let flavor_dir = unsafe { c_str(flavor_dir, "flavor_dir") }?;
        let options_json = unsafe { c_opt_str(options_json, "options_json") }?;
        let session = Session::new(flavor_dir, options_json).map_err(|error| error.to_string())?;
        Ok(Box::into_raw(Box::new(ArrolioPipeline { session })))
    }) {
        Ok(handle) => handle,
        Err(_) => ptr::null_mut(),
    }
}

/// Releases a pipeline handle. Passing NULL is a no-op.
///
/// # Safety
///
/// `pipeline` must be a handle from [`arrolio_pipeline_new`] not yet freed.
#[no_mangle]
pub unsafe extern "C" fn arrolio_pipeline_free(pipeline: *mut ArrolioPipeline) {
    if pipeline.is_null() {
        return;
    }
    unsafe { drop(Box::from_raw(pipeline)) };
}

macro_rules! pipeline_method {
    ($(#[$meta:meta])* $name:ident, $method:ident) => {
        $(#[$meta])*
        ///
        /// # Safety
        ///
        /// `pipeline` must be a live handle; `xml` a valid NUL-terminated
        /// UTF-8 string; `out` writable.
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            pipeline: *const ArrolioPipeline,
            xml: *const c_char,
            out: *mut ArrolioBuffer,
        ) -> c_int {
            match call(|| {
                if pipeline.is_null() {
                    return Err("argument `pipeline` is null".to_string());
                }
                let xml = unsafe { c_str(xml, "xml") }?;
                let session = unsafe { &(*pipeline).session };
                let bytes: Vec<u8> = session
                    .$method(xml)
                    .map_err(|error| error.to_string())?
                    .into();
                unsafe { write_buffer(out, bytes) }
            }) {
                Ok(()) => ARROLIO_OK,
                Err(code) => code,
            }
        }
    };
}

pipeline_method!(
    /// Writes the canonical PSM `layout.json` artifact.
    arrolio_pipeline_layout_json,
    layout_json
);
pipeline_method!(
    /// Writes the canonical PPS artifact.
    arrolio_pipeline_pps_json,
    pps_json
);
pipeline_method!(
    /// Writes the canonical `diagnostics.json` artifact.
    arrolio_pipeline_diagnostics_json,
    diagnostics_json
);
pipeline_method!(
    /// Writes the canonical `content.json` artifact.
    arrolio_pipeline_content_json,
    content_json
);
pipeline_method!(
    /// Writes multi-page PDF document bytes.
    arrolio_pipeline_render_pdf,
    render_pdf
);
pipeline_method!(
    /// Writes a fixed-layout HTML5 document.
    arrolio_pipeline_render_html,
    render_html
);
pipeline_method!(
    /// Writes fixed-layout EPUB 3 bytes.
    arrolio_pipeline_render_epub,
    render_epub
);
pipeline_method!(
    /// Writes a reflowable HTML5 document (Content + CSS projection).
    arrolio_pipeline_render_html_reflowable,
    render_html_reflowable
);
pipeline_method!(
    /// Writes reflowable EPUB 3 bytes (Content + CSS projection).
    arrolio_pipeline_render_epub_reflowable,
    render_epub_reflowable
);
pipeline_method!(
    /// Writes the Web Publication manifest JSON.
    arrolio_pipeline_render_webpub,
    render_webpub
);

/// Writes a JSON array of SVG preview documents for the handle's flavor.
///
/// # Safety
///
/// `pipeline` must be a live handle; `xml` a valid NUL-terminated UTF-8
/// string; `out` writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_pipeline_render_svg_pages(
    pipeline: *const ArrolioPipeline,
    xml: *const c_char,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        if pipeline.is_null() {
            return Err("argument `pipeline` is null".to_string());
        }
        let xml = unsafe { c_str(xml, "xml") }?;
        let session = unsafe { &(*pipeline).session };
        let pages = session
            .render_svg_pages(xml)
            .map_err(|error| error.to_string())?;
        let json = serde_json::to_string(&pages).map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, json.into_bytes()) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Opaque streaming layout session (`arrolio.layout_stream` v1).
pub struct ArrolioStream {
    session: ffi::LayoutStreamSession,
}

/// Opens a streaming layout session for a flavor directory; returns NULL on
/// error (see [`arrolio_last_error`]).
///
/// # Safety
///
/// `flavor_dir` must be a valid NUL-terminated UTF-8 string; `options_json`
/// may be NULL or a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn arrolio_stream_new(
    flavor_dir: *const c_char,
    options_json: *const c_char,
) -> *mut ArrolioStream {
    match call(|| {
        let flavor_dir = unsafe { c_str(flavor_dir, "flavor_dir") }?;
        let options_json = unsafe { c_opt_str(options_json, "options_json") }?;
        let session = ffi::LayoutStreamSession::new(flavor_dir, options_json)
            .map_err(|error| error.to_string())?;
        Ok(Box::into_raw(Box::new(ArrolioStream { session })))
    }) {
        Ok(pointer) => pointer,
        Err(_) => ptr::null_mut(),
    }
}

/// Releases a streaming session. Passing NULL is a no-op.
///
/// # Safety
///
/// `stream` must be a pointer returned by [`arrolio_stream_new`] and not yet
/// freed.
#[no_mangle]
pub unsafe extern "C" fn arrolio_stream_free(stream: *mut ArrolioStream) {
    if !stream.is_null() {
        unsafe { drop(Box::from_raw(stream)) };
    }
}

/// Feeds JSON Lines input chunks into a streaming session; writes newly
/// emitted PageEvent JSON Lines to `out`.
///
/// # Safety
///
/// `stream` must be a live session pointer; `chunk` must be a valid
/// NUL-terminated UTF-8 string; `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_stream_feed(
    stream: *mut ArrolioStream,
    chunk: *const c_char,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        if stream.is_null() {
            return Err("argument `stream` is null".to_string());
        }
        let chunk = unsafe { c_str(chunk, "chunk") }?;
        let session = unsafe { &mut (*stream).session };
        let lines = session.feed(chunk).map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, lines.into_bytes()) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Finishes a streaming session; writes the remaining PageEvent JSON Lines to
/// `out`.
///
/// # Safety
///
/// `stream` must be a live session pointer; `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_stream_finish(
    stream: *mut ArrolioStream,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        if stream.is_null() {
            return Err("argument `stream` is null".to_string());
        }
        let session = unsafe { &mut (*stream).session };
        let lines = session.finish().map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, lines.into_bytes()) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

/// Returns the finalized PDF bytes of a finished streaming session.
///
/// # Safety
///
/// `stream` must be a live session pointer; `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn arrolio_stream_pdf(
    stream: *mut ArrolioStream,
    out: *mut ArrolioBuffer,
) -> c_int {
    match call(|| {
        if stream.is_null() {
            return Err("argument `stream` is null".to_string());
        }
        let session = unsafe { &(*stream).session };
        let pdf = session.pdf().map_err(|error| error.to_string())?;
        unsafe { write_buffer(out, pdf) }
    }) {
        Ok(()) => ARROLIO_OK,
        Err(code) => code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn flavor_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../arrolio/tests/fixtures/flavors/sample")
    }

    fn minimal_xml() -> &'static str {
        r#"<?xml version="1.0" encoding="UTF-8"?>
<doc xmlns="https://example.org/ns" type="presentation">
  <bibdata type="standard">
    <title language="en" type="main">Pipeline test</title>
    <docidentifier>TEST 1</docidentifier>
    <edition>1</edition>
  </bibdata>
  <sections>
    <clause id="c1">
      <fmt-title depth="1">
        <span class="fmt-caption-label"><semx element="autonum">1</semx></span>
        <span class="fmt-caption-delim"><tab/></span>
        <semx element="title">Introduction</semx>
      </fmt-title>
      <p>Hello, world.</p>
    </clause>
  </sections>
</doc>
"#
    }

    fn take(buffer: ArrolioBuffer) -> Vec<u8> {
        assert!(!buffer.data.is_null() || buffer.len == 0);
        let bytes = unsafe { std::slice::from_raw_parts(buffer.data, buffer.len) }.to_vec();
        unsafe { arrolio_buffer_free(buffer) };
        bytes
    }

    fn last_error() -> String {
        unsafe { CStr::from_ptr(arrolio_last_error()) }
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn version_and_abi() {
        let version = unsafe { CStr::from_ptr(arrolio_version()) }
            .to_str()
            .unwrap();
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
        assert_eq!(ARROLIO_FFI_ABI_VERSION, 1);
        assert_eq!(last_error(), "");
    }

    #[test]
    fn errors_set_last_error() {
        let xml = CString::new(minimal_xml()).unwrap();
        let missing = CString::new("/nonexistent/arrolio-flavor").unwrap();
        let mut out = ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        let code = unsafe {
            arrolio_layout_json(
                xml.as_ptr(),
                missing.as_ptr(),
                ptr::null(),
                &mut out as *mut _,
            )
        };
        assert_eq!(code, ARROLIO_ERROR);
        assert!(!last_error().is_empty());

        let handle = unsafe { arrolio_pipeline_new(ptr::null(), ptr::null()) };
        assert!(handle.is_null());
        assert!(last_error().contains("flavor_dir"));
        assert_eq!(last_error(), last_error());
    }

    #[test]
    fn idml_frame_json_export_and_pdf() {
        let zip = arrolio::zip::write_zip(&[
            (
                "mimetype".to_string(),
                b"application/vnd.adobe.indesign-idml-package".to_vec(),
            ),
            (
                "designmap.xml".to_string(),
                br#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Name="T.indd" Language="en"><idPkg:Spread src="Spreads/Spread_s1.xml" /><idPkg:Story src="Stories/Story_st1.xml" /></Document>"#.to_vec(),
            ),
            (
                "Spreads/Spread_s1.xml".to_string(),
                br#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Spread Self="s1" Name="S"><Page Self="p1" Name="1" GeometricBounds="0 0 842 595" /></Spread></idPkg:Spread>"#.to_vec(),
            ),
            (
                "Stories/Story_st1.xml".to_string(),
                br#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="st1"><ParagraphStyleRange><CharacterStyleRange><Content>Hello IDML</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#.to_vec(),
            ),
        ])
        .unwrap();
        let empty = || ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut out = empty();
        assert_eq!(
            unsafe { arrolio_idml_frame_json(zip.as_ptr(), zip.len(), &mut out as *mut _) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let frame_json = String::from_utf8(take(out)).unwrap();
        let frame_value: serde_json::Value = serde_json::from_str(&frame_json).unwrap();
        assert_eq!(frame_value["schema"], "arrolio.frame_document");
        let frame_c = CString::new(frame_json.clone()).unwrap();
        let mut out = empty();
        assert_eq!(
            unsafe { arrolio_idml_frame_export(frame_c.as_ptr(), &mut out as *mut _) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let exported = take(out);
        assert!(exported.starts_with(b"PK\x03\x04"));
        let mut out = empty();
        assert_eq!(
            unsafe { arrolio_idml_frame_pdf(zip.as_ptr(), zip.len(), &mut out as *mut _) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let pdf = take(out);
        assert!(pdf.starts_with(b"%PDF-"));
    }

    #[test]
    fn render_fo_pdf_and_report() {
        let fo = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-family="Times-Roman" font-size="11pt">FFI FO PDF</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
        let fo_c = CString::new(fo).unwrap();
        let options =
            CString::new(r#"{"metadata":{"title":"FFI FO"},"emit_layout_stream":true}"#).unwrap();
        let empty = || ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut out = empty();
        assert_eq!(
            unsafe { arrolio_render_fo_pdf(fo_c.as_ptr(), options.as_ptr(), &mut out as *mut _) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let pdf = take(out);
        assert!(pdf.starts_with(b"%PDF-"));
        let mut out = empty();
        assert_eq!(
            unsafe {
                arrolio_render_fo_pdf_report(fo_c.as_ptr(), options.as_ptr(), &mut out as *mut _)
            },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let report: serde_json::Value = serde_json::from_slice(&take(out)).unwrap();
        assert_eq!(report["pages"], 1);
        assert_eq!(report["profile"], "pdf");
        assert!(report["layout_stream"]
            .as_str()
            .unwrap()
            .contains("stream.end"));
        assert!(report["pdf_sha256"].as_str().unwrap().len() == 64);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn xslt_transform_and_pdf() {
        let xml = r#"<?xml version="1.0"?><doc><title>FFI XSLT</title></doc>"#;
        let xsl = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:template match="/doc">
    <fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
      <fo:layout-master-set>
        <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
          <fo:region-body/>
        </fo:simple-page-master>
      </fo:layout-master-set>
      <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
          <fo:block font-family="Times-Roman" font-size="11pt"><xsl:value-of select="/doc/title"/></fo:block>
        </fo:flow>
      </fo:page-sequence>
    </fo:root>
  </xsl:template>
</xsl:stylesheet>
"#;
        let xml_c = CString::new(xml).unwrap();
        let xsl_c = CString::new(xsl).unwrap();
        let empty = || ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut out = empty();
        assert_eq!(
            unsafe {
                arrolio_xslt_transform(
                    xml_c.as_ptr(),
                    xsl_c.as_ptr(),
                    ptr::null(),
                    &mut out as *mut _,
                )
            },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let fo = String::from_utf8(take(out)).unwrap();
        assert!(fo.contains("FFI XSLT"), "{fo}");
        let mut out = empty();
        assert_eq!(
            unsafe {
                arrolio_render_xslt_pdf(
                    xml_c.as_ptr(),
                    xsl_c.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    &mut out as *mut _,
                )
            },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let pdf = take(out);
        assert!(pdf.starts_with(b"%PDF-"));
        let mut out = empty();
        assert_eq!(
            unsafe {
                arrolio_render_xslt_pdf_report(
                    xml_c.as_ptr(),
                    xsl_c.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    &mut out as *mut _,
                )
            },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let report: serde_json::Value = serde_json::from_slice(&take(out)).unwrap();
        assert_eq!(report["pages"], 1);
        assert!(report["pdf_sha256"].as_str().unwrap().len() == 64);
    }

    #[test]
    fn layout_stream_events_pdf_and_session() {
        let flavor = CString::new(flavor_dir().to_str().unwrap()).unwrap();
        let events = "{\"protocol\":1,\"seq\":0,\"kind\":\"flow.document_start\",\"payload\":{\"metadata\":{\"title\":\"Stream\"}}}\n{\"protocol\":1,\"seq\":1,\"kind\":\"flow.paragraph_start\",\"payload\":{\"style\":\"body\"}}\n{\"protocol\":1,\"seq\":2,\"kind\":\"flow.text_run\",\"payload\":{\"text\":\"Hello stream\"}}\n{\"protocol\":1,\"seq\":3,\"kind\":\"flow.paragraph_end\",\"payload\":{}}\n{\"protocol\":1,\"seq\":4,\"kind\":\"flow.document_end\",\"payload\":{}}\n";
        let events_c = CString::new(events).unwrap();
        let empty = || ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut out = empty();
        assert_eq!(
            unsafe {
                arrolio_layout_stream_events(
                    events_c.as_ptr(),
                    flavor.as_ptr(),
                    ptr::null(),
                    &mut out as *mut _,
                )
            },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let event_lines = String::from_utf8(take(out)).unwrap();
        assert!(
            event_lines.contains("\"kind\":\"page.start\""),
            "{event_lines}"
        );
        assert!(
            event_lines.contains("\"kind\":\"stream.end\""),
            "{event_lines}"
        );

        let mut out = empty();
        assert_eq!(
            unsafe {
                arrolio_layout_stream_pdf(
                    events_c.as_ptr(),
                    flavor.as_ptr(),
                    ptr::null(),
                    &mut out as *mut _,
                )
            },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let pdf = take(out);
        assert!(pdf.starts_with(b"%PDF-"));

        let stream = unsafe { arrolio_stream_new(flavor.as_ptr(), ptr::null()) };
        assert!(!stream.is_null(), "error: {}", last_error());
        let mut out = empty();
        assert_eq!(
            unsafe { arrolio_stream_feed(stream, events_c.as_ptr(), &mut out as *mut _) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let mut collected = String::from_utf8(take(out)).unwrap();
        let mut out = empty();
        assert_eq!(
            unsafe { arrolio_stream_finish(stream, &mut out as *mut _) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        collected.push_str(&String::from_utf8(take(out)).unwrap());
        assert_eq!(collected, event_lines);
        let mut out = empty();
        assert_eq!(
            unsafe { arrolio_stream_pdf(stream, &mut out as *mut _) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        assert_eq!(take(out), pdf);
        unsafe { arrolio_stream_free(stream) };
        unsafe { arrolio_stream_free(ptr::null_mut()) };
    }

    #[test]
    fn validate_json_roundtrip() {
        let doc = CString::new(
            r#"{"schema":"arrolio.content","schema_version":"0.1.0","meta":{},"body":[]}"#,
        )
        .unwrap();
        let mut out = ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            unsafe { arrolio_validate_json(doc.as_ptr(), &mut out as *mut _) },
            ARROLIO_OK
        );
        let text = String::from_utf8(take(out)).unwrap();
        assert!(text.contains("\"kind\":\"content\""), "{text}");
    }

    #[test]
    fn compile_css_c_abi() {
        let css =
            CString::new("@page { size: A4; margin: 20mm; } body { font-size: 11pt; }").unwrap();
        let mut out = ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            unsafe { arrolio_compile_css(css.as_ptr(), &mut out as *mut _) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let text = String::from_utf8(take(out)).unwrap();
        assert!(text.contains("\"layout_spec\""), "{text}");
        assert!(text.contains("\"diagnostics\""), "{text}");
    }

    #[test]
    fn reflowable_and_webpub_c_abi() {
        let flavor = CString::new(flavor_dir().to_str().unwrap()).unwrap();
        let xml = CString::new(minimal_xml()).unwrap();
        let empty = || ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };

        let mut out = empty();
        assert_eq!(
            unsafe {
                arrolio_render_html_reflowable(
                    xml.as_ptr(),
                    flavor.as_ptr(),
                    ptr::null(),
                    &mut out as *mut _,
                )
            },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let html = String::from_utf8(take(out)).unwrap();
        assert!(html.starts_with("<!DOCTYPE html>"), "{html}");

        let mut out = empty();
        assert_eq!(
            unsafe {
                arrolio_render_epub_reflowable(
                    xml.as_ptr(),
                    flavor.as_ptr(),
                    ptr::null(),
                    &mut out as *mut _,
                )
            },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let epub = take(out);
        assert!(epub.starts_with(b"PK"));

        let mut out = empty();
        assert_eq!(
            unsafe {
                arrolio_render_webpub(
                    xml.as_ptr(),
                    flavor.as_ptr(),
                    ptr::null(),
                    &mut out as *mut _,
                )
            },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let manifest = String::from_utf8(take(out)).unwrap();
        assert!(manifest.contains("\"readingOrder\""), "{manifest}");

        let handle = unsafe { arrolio_pipeline_new(flavor.as_ptr(), ptr::null()) };
        assert!(!handle.is_null(), "error: {}", last_error());
        let mut out = empty();
        assert_eq!(
            unsafe { arrolio_pipeline_render_webpub(handle, xml.as_ptr(), &mut out as *mut _) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let via_handle = String::from_utf8(take(out)).unwrap();
        assert_eq!(via_handle, manifest);
        unsafe { arrolio_pipeline_free(handle) };
    }

    #[test]
    fn pipeline_handle_renders_artifacts() {
        let flavor = CString::new(flavor_dir().to_str().unwrap()).unwrap();
        let handle = unsafe { arrolio_pipeline_new(flavor.as_ptr(), ptr::null()) };
        assert!(!handle.is_null(), "error: {}", last_error());

        let xml = CString::new(minimal_xml()).unwrap();
        let mut layout = ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            unsafe { arrolio_pipeline_layout_json(handle, xml.as_ptr(), &mut layout) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let layout = String::from_utf8(take(layout)).unwrap();
        assert!(layout.contains("\"schema\": \"arrolio.psm\""), "{layout}");

        let mut pdf = ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            unsafe { arrolio_pipeline_render_pdf(handle, xml.as_ptr(), &mut pdf) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let pdf = take(pdf);
        assert!(pdf.starts_with(b"%PDF-"), "pdf header missing");

        let mut svg = ArrolioBuffer {
            data: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            unsafe { arrolio_pipeline_render_svg_pages(handle, xml.as_ptr(), &mut svg) },
            ARROLIO_OK,
            "error: {}",
            last_error()
        );
        let svg = String::from_utf8(take(svg)).unwrap();
        assert!(svg.starts_with('['), "{svg}");
        assert!(svg.contains("<svg"), "{svg}");

        unsafe { arrolio_pipeline_free(handle) };
        unsafe { arrolio_pipeline_free(ptr::null_mut()) };
        unsafe {
            arrolio_buffer_free(ArrolioBuffer {
                data: ptr::null_mut(),
                len: 0,
            })
        };
    }
}
