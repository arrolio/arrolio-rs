# Wave-2 parity gate

Status: 2027-01-01. Tracks issue arrolio-rs#198.

## Baselines

- OIML r060/1 reference parity: **91.98% raw** / **100% reference-valid**
  (pages 1–27; page 28 is a documented stale reference slice — mn2pdf v2.55
  lists 6 bibliography entries where the source XML has 12).
- Model artifacts: canonical PSM, PPS, Content and LayoutSpec envelopes
  validate against their JSON schemas; generated `layout.json` / PPS pages
  from the stream protocol fixture are schema-valid.
- Determinism: repeated layout/render produces byte-identical PSM/PPS/PDF;
  stream input chunking (including UTF-8 splits) is byte-identical.
- Conformance: PDF/A-4/4f/4e, PDF/UA-2, WTPDF 1.0 profile outputs are
  deterministic and carry their profile markers (see `pdf_conformance`
  gate); PDF/X prepress belongs to eikogram-pdf.
- Provenance: stream PDF digests bind the C2PA-style manifest
  (`asset_hash.hash` equals the PDF SHA-256, 64-hex `manifest_id`).
- Vertical/CJK: FOP `page-number_japanese_issue7.xml` lays out as
  一 二 二十 二十一; `PDFVert.fo` lays out as three vertical pages 123–125
  with vertical Japanese page numbers; PSM/PPS/PDF digests are pinned in
  `crates/arrolio/tests/fixtures/golden/fop_pdfvert.json`.
- AXF: the 186-extension `arrolio.axf-compat` catalog is intact and used by
  the FO front end (`axf_extensions` gate).
- 100-page benchmark: `performance_budget` gate (layout + PPS + PDF within
  budget, deterministic output).
- IDML: fixture packages parse and export deterministically.

## How to run

```sh
scripts/parity_gate.sh
```

Or run individual targets, for example:

```sh
cargo test --test wave2_parity_gate -- --nocapture
cargo test --test oiml_parity -- --nocapture   # needs local OIML samples
cargo test --test fop_vertical_cjk
cargo test --test stream_protocol_goldens
```

The OIML gate uses the local mn2pdf reference corpus when present
(`ARROLIO_OIML_FIXTURE`, `ARROLIO_OIML_REFERENCE`, `ARROLIO_OIML_FLAVOR`,
`ARROLIO_OIML_ORACLE_LAYOUT`, `ARROLIO_OIML_MIN_SIMILARITY`) and skips
cleanly on machines without it.

## Known blockers / follow-ups

- XSLT/FO Java-free pipeline parity (mn2pdf#503) depends on the moxml XSLT
  extension/streaming APIs (moxml-rs#111 and binding issues) and leptris
  XSLT 3.0 streaming/schema-aware support (#2691–#2693); the FO front end,
  FOP vertical/CJK and AXF layers are in place and gated here.
- Full IDML frame/story composition goldens are tracked by arrolio-rs#194
  and the frame composition issue; the fixture round-trip is gated here.
- Cross-runtime byte parity for the new stream/frame/IDML APIs is gated in
  the Ruby/Python/TypeScript binding repositories against the shared
  `arrolio.layout_stream` v1 golden corpus.
