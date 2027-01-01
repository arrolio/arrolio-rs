# FO-XML → PDF API (pure Rust, no JVM)

Status: implemented in `crates/arrolio/src/fo_pdf.rs` (arrolio-rs), exposed
through the `arrolio` crate, the `arrolio` CLI (`fo-pdf`), the C ABI
(`arrolio_render_fo_pdf`, `arrolio_render_fo_pdf_report`), wasm
(`render_fo_pdf`, `render_fo_pdf_report`) and the Ruby native module
(`Arrolio::Native._render_fo_pdf`, `._render_fo_pdf_report`).

This is the agreed contract with MXG and eikogram-pdf/claricle (2027-01-01).

## Input contract

- Canonical input: **XSL-FO 1.1 XML** produced by a flavor XSLT from
  presentation XML, plus a `base_dir` for relative resources (`fo:external-graphic`
  `src`, `file:` URIs) and optional font directories / explicit font paths.
- `arrolio.layout_stream` v1 FlowEvents are **not** the primary input. They
  remain an optional diagnostic/verification output derived from the laid-out
  PSM/PPS pages when `emit_layout_stream` is requested.
- XSLT 2.0/3.0 transformations with flavor extension functions are a separate
  workstream (`arrolio-rs#193`, leptris/moxml XSLT engine). This API starts at
  already-generated FO XML; no JVM is involved.

## Rust API

```rust
use arrolio::fo_pdf::{render_pdf, FoOutputProfile, FoRenderOptions};
use arrolio::render_pdf::DocumentMetadata;

let options = FoRenderOptions {
    base_dir: Some("/path/to/build".into()),
    font_dirs: vec!["/path/to/fonts".into()],
    font_paths: Default::default(),
    page_master: None,
    metadata: DocumentMetadata {
        title: Some("Edition".into()),
        lang: Some("en".into()),
        ..DocumentMetadata::default()
    },
    profile: FoOutputProfile::Pdf,
    emit_layout_stream: true,
    ..FoRenderOptions::default()
};
let report = render_pdf(&fo_xml, &options)?;
// report.bytes: PDF bytes
// report.diagnostics: typed FO/layout/lowering/render diagnostics
// report.psm / report.pps: canonical layouts
// report.layout_stream_jsonl: Option<String> (arrolio.layout_stream v1)
```

Also re-exported at the crate root as `arrolio::render_fo_pdf` with
`FoRenderOptions`, `FoRenderReport`, `FoOutputProfile`.

Font resolution order: explicit `font_paths` name → path overrides →
`font_dirs` scanned before system defaults (`~/.fontist/fonts`,
`/Library/Fonts`, `/System/Library/Fonts`, `~/Library/Fonts`) → standard-14.
Resolved paths are registered in the metrics registry before layout and
forwarded to the renderer for embedding.

### Profiles

| Name | Engineering path |
|---|---|---|
| `pdf` (default) | Arrolio render path; deterministic bytes |
| `pdfa4`, `pdfa4f`, `pdfa4e`, `pdfua2`, `wtpdf1r`, `wtpdf1a` | Arrolio render path conformance (`PdfConformance`) |
| `pdfa2b` | eikogram-pdf `prepress::write_pdfa2b` |
| `pdfx4` | eikogram-pdf `prepress::write_pdfx4`; requires CMYK ICC profile and output condition |
| `pdfx1a2003` | eikogram-pdf `prepress::write_pdfx1a`; requires CMYK ICC profile; content must already be DeviceCMYK/flattened (no flattener yet — eikogram names blockers) |

`icc_profile` (bytes), `output_condition` (default `Custom`) and
`metadata_date` (default `1970-01-01T00:00:00Z` for determinism) control the
prepress profiles. eikogram `check_pdfa2b` / `check_pdfx4` / `check_pdfx1a`
results are surfaced as `ARO-PDF-PROFILE-001` warning diagnostics.

## CLI

```sh
arrolio fo-pdf input.fo -o out.pdf \
  --base-dir build --font-dir fonts --font "Times-Roman=/path/Times.ttf" \
  --profile pdf --metadata title="Edition" --metadata lang=en \
  --events out.events.jsonl
```

`--profile` accepts all names in the table above. `--icc-profile <path>` and
`--output-condition <id>` feed `pdfx4`/`pdfx1a2003`. `--events <path>` writes
the canonical `arrolio.layout_stream` v1 JSON Lines. `--manifest <path>`
writes the normalized golden manifest JSON (PDF structure read back through
eikogram-pdf: 1-based page boxes, actual PDF font dictionaries with
embedded/subset flags, structure tags, links/outlines, XMP/output-intent
digests, text hashes, diagnostics and deterministic PDF digest).

## C ABI / wasm / Ruby

- `arrolio_render_fo_pdf(fo_xml, options_json, out)` → PDF bytes in an
  `ArrolioBuffer`.
- `arrolio_render_fo_pdf_report(fo_xml, options_json, out)` → canonical JSON
  `{pdf_sha256, pages, profile, diagnostics, layout_stream}`.
- `options_json` keys: `base_dir`, `font_dirs`, `font_paths`, `page_master`,
  `metadata`, `profile`, `icc_profile_path`, `output_condition`,
  `metadata_date`, `emit_layout_stream`. Unknown keys are rejected.
- wasm: `render_fo_pdf`, `render_fo_pdf_report`.
- Ruby: `Arrolio::Native._render_fo_pdf(fo_xml, options_json = nil)` and
  `._render_fo_pdf_report(fo_xml, options_json = nil)`.

## Ownership split (stack)

- **Arrolio** owns FO parse/layout/pagination, PSM/PPS, content operations,
  font embedding plan, conformance/accessibility/provenance policy and the
  provenance/C2PA manifest plus attachment relationship descriptors.
- **eikogram-pdf** owns PDF byte/object emission and prepress: page boxes,
  marks, inks, overprint/transparency, OCG, output intents, XMP, PDF/X-4,
  PDF/X-1a:2003, PDF/A-2b, PDF/A-4/UA-2/WTPDF writers, links/outline,
  structure tree and the attachments/embedded-file API
  (`prepress::{EmbeddedFileDescriptor, AfRelationship, add_attachments}` in
  eikogram-pdf 0.1.4).
- **fontist/fontisan** own font discovery/resolution and face facts/shaping.
  The current FO API accepts explicit paths/directories; migrating
  `font_scanner`/`font_embed`/`gsub`/`gpos`/`fontmetrics` to fontist-rs and
  fontisan-rs (never harfrust) is the next font wave.

## Fixtures and normalized goldens

Agreed with MXG: normalized JSON manifest
`{fixture, fo_sha256, input_options, pdf:{pages, page_size_pt,
page_texts_sha256_by_page, geometry_boxes, fonts, outlines, links, images,
structure_tags, profile:{name, conformance, output_intent, xmp_sha}},
diagnostics, deterministic_run_sha256}` compared on normalized fields plus
same-input deterministic SHA (not raw bytes across dates/UUIDs).

First fixtures: simple A4 FO (tests in `crates/arrolio/tests/fo_pdf.rs`),
`PDFVert.fo` + `page-number_japanese_issue7.xml`, MXG S-4 complete edition FO
(`/Users/mulgogi/src/mn/release-gate-s4-run6/6-iho-s4/build/targets/s4-edition/edition.pdf.fo.xml`),
BIPM SI Brochure FO once persisted, PDFA spec-pdf-core FO next. Fixture
manifest/copies land under MXG `next-graph/spec/fixtures/arrolio-v1/` after
Gate 2.
