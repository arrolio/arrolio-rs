/*
 * Smoke consumer for the arrolio C ABI.
 *
 * Build (after `cargo build -p arrolio-ffi --release`):
 *   cc crates/arrolio-ffi/examples/layout.c -I crates/arrolio-ffi/include \
 *     -o /tmp/arrolio_layout_c -L target/release -larrolio
 *
 * Run:
 *   LD_LIBRARY_PATH=target/release /tmp/arrolio_layout_c \
 *     crates/arrolio/tests/fixtures/flavors/sample \
 *     crates/arrolio/tests/fixtures/sample.xml /tmp/arrolio-sample.pdf
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "arrolio.h"

static char *read_file(const char *path) {
  FILE *file = fopen(path, "rb");
  if (!file) {
    fprintf(stderr, "cannot open %s\n", path);
    return NULL;
  }
  if (fseek(file, 0, SEEK_END) != 0) {
    fclose(file);
    return NULL;
  }
  long size = ftell(file);
  if (size < 0 || fseek(file, 0, SEEK_SET) != 0) {
    fclose(file);
    return NULL;
  }
  char *data = (char *)malloc((size_t)size + 1);
  if (!data) {
    fclose(file);
    return NULL;
  }
  if (size > 0 && fread(data, 1, (size_t)size, file) != (size_t)size) {
    free(data);
    fclose(file);
    return NULL;
  }
  data[size] = '\0';
  fclose(file);
  return data;
}

static int fail(const char *what) {
  fprintf(stderr, "%s: %s\n", what, arrolio_last_error());
  return 1;
}

static int contains(const uint8_t *data, size_t len, const char *needle) {
  size_t needle_len = strlen(needle);
  if (needle_len == 0) {
    return 1;
  }
  if (len < needle_len) {
    return 0;
  }
  for (size_t i = 0; i + needle_len <= len; i++) {
    if (memcmp(data + i, needle, needle_len) == 0) {
      return 1;
    }
  }
  return 0;
}

int main(int argc, char **argv) {
  if (argc < 3) {
    fprintf(stderr, "usage: %s <flavor_dir> <doc.xml> [out.pdf]\n", argv[0]);
    return 2;
  }
  char *xml = read_file(argv[2]);
  if (!xml) {
    return 1;
  }

  printf("arrolio %s (C ABI %d)\n", arrolio_version(), ARROLIO_FFI_ABI_VERSION);

  ArrolioPipeline *pipeline = arrolio_pipeline_new(argv[1], NULL);
  if (!pipeline) {
    free(xml);
    return fail("pipeline_new");
  }

  ArrolioBuffer layout = {0};
  if (arrolio_pipeline_layout_json(pipeline, xml, &layout) != ARROLIO_OK) {
    arrolio_pipeline_free(pipeline);
    free(xml);
    return fail("layout_json");
  }
  if (!contains(layout.data, layout.len, "\"arrolio.psm\"")) {
    fprintf(stderr, "layout.json does not carry the arrolio.psm schema\n");
    arrolio_buffer_free(layout);
    arrolio_pipeline_free(pipeline);
    free(xml);
    return 1;
  }
  printf("layout.json: %zu bytes (arrolio.psm)\n", layout.len);
  arrolio_buffer_free(layout);

  ArrolioBuffer pps = {0};
  if (arrolio_pipeline_pps_json(pipeline, xml, &pps) != ARROLIO_OK) {
    arrolio_pipeline_free(pipeline);
    free(xml);
    return fail("pps_json");
  }
  printf("pps.json: %zu bytes\n", pps.len);
  arrolio_buffer_free(pps);

  ArrolioBuffer pdf = {0};
  if (arrolio_pipeline_render_pdf(pipeline, xml, &pdf) != ARROLIO_OK) {
    arrolio_pipeline_free(pipeline);
    free(xml);
    return fail("render_pdf");
  }
  if (pdf.len < 5 || memcmp(pdf.data, "%PDF-", 5) != 0) {
    fprintf(stderr, "render_pdf did not return a PDF header\n");
    arrolio_buffer_free(pdf);
    arrolio_pipeline_free(pipeline);
    free(xml);
    return 1;
  }
  printf("pdf: %zu bytes\n", pdf.len);
  if (argc > 3) {
    FILE *out = fopen(argv[3], "wb");
    if (!out || fwrite(pdf.data, 1, pdf.len, out) != pdf.len) {
      fprintf(stderr, "cannot write %s\n", argv[3]);
      if (out) {
        fclose(out);
      }
      arrolio_buffer_free(pdf);
      arrolio_pipeline_free(pipeline);
      free(xml);
      return 1;
    }
    fclose(out);
    printf("wrote %s\n", argv[3]);
  }
  arrolio_buffer_free(pdf);

  /* One-shot entry point and its error path. */
  ArrolioBuffer summary = {0};
  const char *content =
      "{\"schema\":\"arrolio.content\",\"schema_version\":\"0.1.0\",\"meta\":{},\"body\":[]}";
  if (arrolio_validate_json(content, &summary) != ARROLIO_OK) {
    arrolio_pipeline_free(pipeline);
    free(xml);
    return fail("validate_json");
  }
  printf("validate_json: %.*s", (int)summary.len, (const char *)summary.data);
  arrolio_buffer_free(summary);

  ArrolioBuffer ignored = {0};
  if (arrolio_layout_json(xml, "/nonexistent/arrolio-flavor", NULL, &ignored) == ARROLIO_OK) {
    fprintf(stderr, "layout_json unexpectedly succeeded on a missing flavor\n");
    arrolio_pipeline_free(pipeline);
    free(xml);
    return 1;
  }
  printf("missing flavor error: %s\n", arrolio_last_error());

  arrolio_pipeline_free(pipeline);
  free(xml);
  printf("ok\n");
  return 0;
}
