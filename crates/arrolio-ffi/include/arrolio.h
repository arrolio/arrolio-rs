/*
 * arrolio.h — C ABI for the Arrolio paged-media engine.
 *
 * The library is a single cdylib (libarrolio.{so,dylib,dll}) exposing a
 * JSON-in/JSON-out surface plus an opaque pipeline handle. Every string
 * argument is UTF-8 and NUL-terminated; `options_json` may be NULL.
 *
 * Error protocol: functions returning `int` return `ARROLIO_OK` (0) on
 * success, `ARROLIO_ERROR` (1) on an engine/argument error and
 * `ARROLIO_ERROR_PANIC` (2) if the engine panicked. On failure
 * `arrolio_last_error()` returns a message for the calling thread; the
 * pointer is valid until the next arrolio call on that thread.
 *
 * Buffers returned through `ArrolioBuffer` are owned by the caller and
 * released with `arrolio_buffer_free`. They are not NUL-terminated; use
 * `len`.
 */
#ifndef ARROLIO_H
#define ARROLIO_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define ARROLIO_FFI_ABI_VERSION 1

#define ARROLIO_OK 0
#define ARROLIO_ERROR 1
#define ARROLIO_ERROR_PANIC 2

typedef struct ArrolioBuffer {
  uint8_t *data;
  size_t len;
} ArrolioBuffer;

typedef struct ArrolioPipeline ArrolioPipeline;

/* Engine crate version, e.g. "0.1.0". Static string; do not free. */
const char *arrolio_version(void);

/* Last error message for the calling thread ("" when none). */
const char *arrolio_last_error(void);

/* Releases a buffer returned through `ArrolioBuffer`. */
void arrolio_buffer_free(ArrolioBuffer buffer);

/* --- One-shot JSON entry points -------------------------------------- */

/* PSM `layout.json` artifact. */
int arrolio_layout_json(const char *xml, const char *flavor_dir,
                        const char *options_json, ArrolioBuffer *out);

/* PPS artifact. */
int arrolio_pps_json(const char *xml, const char *flavor_dir,
                     const char *options_json, ArrolioBuffer *out);

/* `diagnostics.json` artifact. */
int arrolio_diagnostics_json(const char *xml, const char *flavor_dir,
                             const char *options_json, ArrolioBuffer *out);

/* `content.json` artifact. */
int arrolio_content_json(const char *xml, const char *flavor_dir,
                         const char *options_json, ArrolioBuffer *out);

/* Multi-page PDF document bytes. */
int arrolio_render_pdf(const char *xml, const char *flavor_dir,
                       const char *options_json, ArrolioBuffer *out);

/* JSON array of SVG preview documents, one string per page. */
int arrolio_render_svg_pages(const char *xml, const char *flavor_dir,
                             const char *options_json, ArrolioBuffer *out);

/* Fixed-layout HTML5 document. */
int arrolio_render_html(const char *xml, const char *flavor_dir,
                        const char *options_json, ArrolioBuffer *out);

/* Fixed-layout EPUB 3 bytes. */
int arrolio_render_epub(const char *xml, const char *flavor_dir,
                        const char *options_json, ArrolioBuffer *out);

/* Reflowable HTML5 document (Content + CSS projection). */
int arrolio_render_html_reflowable(const char *xml, const char *flavor_dir,
                                   const char *options_json,
                                   ArrolioBuffer *out);

/* Reflowable EPUB 3 bytes (Content + CSS projection). */
int arrolio_render_epub_reflowable(const char *xml, const char *flavor_dir,
                                   const char *options_json,
                                   ArrolioBuffer *out);

/* Web Publication manifest JSON. */
int arrolio_render_webpub(const char *xml, const char *flavor_dir,
                          const char *options_json, ArrolioBuffer *out);

/* IDML frame model: package bytes -> canonical frame_document JSON,
 * canonical frame_document JSON -> deterministic IDML package bytes, and
 * package bytes -> frame-layout PDF bytes. */
int arrolio_idml_frame_json(const uint8_t *data, size_t len, ArrolioBuffer *out);
int arrolio_idml_frame_export(const char *frame_json, ArrolioBuffer *out);
int arrolio_idml_frame_pdf(const uint8_t *data, size_t len, ArrolioBuffer *out);
/* Pure-Rust XSL-FO 1.1 -> PDF (no JVM). Options JSON accepts base_dir,
 * font_dirs, font_paths, page_master, metadata, profile, icc_profile_path,
 * output_condition, metadata_date, emit_layout_stream. */
int arrolio_render_fo_pdf(const char *fo_xml, const char *options_json,
                          ArrolioBuffer *out);
int arrolio_render_fo_pdf_report(const char *fo_xml, const char *options_json,
                                 ArrolioBuffer *out);

/* Java-free XSLT -> XSL-FO -> PDF via moxml/leptris. params_json is a JSON
 * object of string top-level XSLT parameters. */
int arrolio_xslt_transform(const char *xml, const char *stylesheet,
                           const char *params_json, ArrolioBuffer *out);
int arrolio_render_xslt_pdf(const char *xml, const char *stylesheet,
                            const char *params_json, const char *options_json,
                            ArrolioBuffer *out);
int arrolio_render_xslt_pdf_report(const char *xml, const char *stylesheet,
                                   const char *params_json,
                                   const char *options_json,
                                   ArrolioBuffer *out);

/* Streaming layout session (`arrolio.layout_stream` v1): JSON Lines events
 * in -> canonical PageEvent JSON Lines out / PDF bytes. */
int arrolio_layout_stream_events(const char *events_jsonl,
                                 const char *flavor_dir,
                                 const char *options_json,
                                 ArrolioBuffer *out);
int arrolio_layout_stream_pdf(const char *events_jsonl,
                              const char *flavor_dir,
                              const char *options_json,
                              ArrolioBuffer *out);

/* Opaque incremental streaming session handle. */
typedef struct ArrolioStream ArrolioStream;

ArrolioStream *arrolio_stream_new(const char *flavor_dir,
                                  const char *options_json);
void arrolio_stream_free(ArrolioStream *stream);
int arrolio_stream_feed(ArrolioStream *stream, const char *chunk,
                        ArrolioBuffer *out);
int arrolio_stream_finish(ArrolioStream *stream, ArrolioBuffer *out);
int arrolio_stream_pdf(const ArrolioStream *stream, ArrolioBuffer *out);

/* Compiles CSS Paged Media; writes {"layout_spec", "diagnostics"}. */
int arrolio_compile_css(const char *css, ArrolioBuffer *out);

/* Validates a JSON model document; writes {"schema","schema_version","kind"}. */
int arrolio_validate_json(const char *text, ArrolioBuffer *out);

/* Writes the model-language dialect keyword ("psm", "pps", "layoutspec"). */
int arrolio_detect_dialect(const char *input, ArrolioBuffer *out);

/* Canonical projection of a model-language document. */
int arrolio_format_model_language(const char *input, ArrolioBuffer *out);

/* --- Pipeline handle ------------------------------------------------ */

/* Loads the flavor directory once. Returns NULL on error. */
ArrolioPipeline *arrolio_pipeline_new(const char *flavor_dir,
                                      const char *options_json);

/* Releases a pipeline handle. Passing NULL is a no-op. */
void arrolio_pipeline_free(ArrolioPipeline *pipeline);

int arrolio_pipeline_layout_json(const ArrolioPipeline *pipeline,
                                 const char *xml, ArrolioBuffer *out);
int arrolio_pipeline_pps_json(const ArrolioPipeline *pipeline,
                              const char *xml, ArrolioBuffer *out);
int arrolio_pipeline_diagnostics_json(const ArrolioPipeline *pipeline,
                                      const char *xml, ArrolioBuffer *out);
int arrolio_pipeline_content_json(const ArrolioPipeline *pipeline,
                                  const char *xml, ArrolioBuffer *out);
int arrolio_pipeline_render_pdf(const ArrolioPipeline *pipeline,
                                const char *xml, ArrolioBuffer *out);
int arrolio_pipeline_render_svg_pages(const ArrolioPipeline *pipeline,
                                      const char *xml, ArrolioBuffer *out);
int arrolio_pipeline_render_html(const ArrolioPipeline *pipeline,
                                 const char *xml, ArrolioBuffer *out);
int arrolio_pipeline_render_epub(const ArrolioPipeline *pipeline,
                                 const char *xml, ArrolioBuffer *out);
int arrolio_pipeline_render_html_reflowable(const ArrolioPipeline *pipeline,
                                            const char *xml,
                                            ArrolioBuffer *out);
int arrolio_pipeline_render_epub_reflowable(const ArrolioPipeline *pipeline,
                                            const char *xml,
                                            ArrolioBuffer *out);
int arrolio_pipeline_render_webpub(const ArrolioPipeline *pipeline,
                                   const char *xml, ArrolioBuffer *out);

#ifdef __cplusplus
}
#endif

#endif /* ARROLIO_H */
