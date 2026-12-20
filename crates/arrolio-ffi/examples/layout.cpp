// Smoke consumer for the arrolio C ABI from C++17.
//
// Build (after `cargo build -p arrolio-ffi --release`):
//   c++ -std=c++17 crates/arrolio-ffi/examples/layout.cpp \
//     -I crates/arrolio-ffi/include -o /tmp/arrolio_layout_cpp \
//     -L target/release -larrolio
//
// Run:
//   LD_LIBRARY_PATH=target/release /tmp/arrolio_layout_cpp \
//     crates/arrolio/tests/fixtures/flavors/sample \
//     crates/arrolio/tests/fixtures/sample.xml

#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <iterator>
#include <sstream>
#include <stdexcept>
#include <string>

#include "arrolio.h"

namespace {

std::string read_file(const char *path) {
  std::ifstream input(path, std::ios::binary);
  if (!input) {
    throw std::runtime_error(std::string("cannot open ") + path);
  }
  return std::string(std::istreambuf_iterator<char>(input),
                     std::istreambuf_iterator<char>());
}

std::string take_buffer(ArrolioBuffer buffer) {
  std::string text(reinterpret_cast<const char *>(buffer.data), buffer.len);
  arrolio_buffer_free(buffer);
  return text;
}

}  // namespace

int main(int argc, char **argv) {
  if (argc < 3) {
    std::fprintf(stderr, "usage: %s <flavor_dir> <doc.xml>\n", argv[0]);
    return 2;
  }
  try {
    const std::string xml = read_file(argv[2]);
    std::printf("arrolio %s (C ABI %d)\n", arrolio_version(),
                ARROLIO_FFI_ABI_VERSION);

    ArrolioPipeline *pipeline = arrolio_pipeline_new(argv[1], nullptr);
    if (pipeline == nullptr) {
      throw std::runtime_error(std::string("pipeline_new: ") +
                               arrolio_last_error());
    }

    ArrolioBuffer layout = {nullptr, 0};
    if (arrolio_pipeline_layout_json(pipeline, xml.c_str(), &layout) !=
        ARROLIO_OK) {
      arrolio_pipeline_free(pipeline);
      throw std::runtime_error(std::string("layout_json: ") +
                               arrolio_last_error());
    }
    const std::string layout_text = take_buffer(layout);
    if (layout_text.find("\"arrolio.psm\"") == std::string::npos) {
      arrolio_pipeline_free(pipeline);
      throw std::runtime_error("layout.json lacks the arrolio.psm schema");
    }
    std::printf("layout.json: %zu bytes (arrolio.psm)\n", layout_text.size());

    ArrolioBuffer svg = {nullptr, 0};
    if (arrolio_pipeline_render_svg_pages(pipeline, xml.c_str(), &svg) !=
        ARROLIO_OK) {
      arrolio_pipeline_free(pipeline);
      throw std::runtime_error(std::string("render_svg_pages: ") +
                               arrolio_last_error());
    }
    const std::string svg_text = take_buffer(svg);
    if (svg_text.empty() || svg_text.front() != '[') {
      arrolio_pipeline_free(pipeline);
      throw std::runtime_error("render_svg_pages did not return a JSON array");
    }
    std::printf("svg pages json: %zu bytes\n", svg_text.size());

    ArrolioBuffer pdf = {nullptr, 0};
    if (arrolio_pipeline_render_pdf(pipeline, xml.c_str(), &pdf) !=
        ARROLIO_OK) {
      arrolio_pipeline_free(pipeline);
      throw std::runtime_error(std::string("render_pdf: ") +
                               arrolio_last_error());
    }
    const std::string pdf_text = take_buffer(pdf);
    if (pdf_text.rfind("%PDF-", 0) != 0) {
      arrolio_pipeline_free(pipeline);
      throw std::runtime_error("render_pdf did not return a PDF header");
    }
    std::printf("pdf: %zu bytes\n", pdf_text.size());

    arrolio_pipeline_free(pipeline);
  } catch (const std::exception &error) {
    std::fprintf(stderr, "error: %s\n", error.what());
    return 1;
  }
  std::printf("ok\n");
  return 0;
}
