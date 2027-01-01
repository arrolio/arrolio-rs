# FOP fork vertical/CJK port ledger

Source fork: `metanorma/xmlgraphics-fop` (Apache License 2.0). Reference
sources and fixtures remain in that repository; Arrolio carries copies of
the fixtures under `crates/arrolio/tests/fixtures/fop/` for parity tests.

## Feature matrix

| Feature | FOP fork origin | Arrolio implementation | Status |
|---|---|---|---|
| Vertical writing modes, vertical glyph advances/orientations, `vmtx`/`VORG` | `7d3c1094b` (PRs #1, #62, #81) | Arrolio `WritingMode`, `TextOrientation`, vertical engine (`tests/vertical_writing.rs`, `tests/vertical_fragmentation.rs`) | Implemented; FOP fork fixtures compile against the FO front end |
| Japanese page numbers (`format="一"`, `initial-page-number`) | `f7c5e66da` (PRs #9, #35, #78), `JapaneseToNumbers` | `numerals::japanese_numeral`, `numerals::format_page_number`, `PageSequenceStart::page_number_format`, engine page-sequence `format`/`initial-page-number` | Implemented and tested against `page-number_japanese_issue7.xml` (`一 二 二十 二十一`) |
| Rotated Japanese page numbers | `1958ca013` (PRs #40, #42) | Page-master `writing-mode` propagated to sequences and page furniture: vertical Ttb furniture runs (upright kanji, rotated Latin/digits); `PDFVert.fo` golden | Implemented and verified: footers 百二十三/百二十四/百二十五 set vertically upright in vertical writing; Latin runs rotated |
| Missing glyph / `GlyphSubstitutionTable` fix | `f64cff9c7` / `faaf0b905` (issue #98, PR #99) | Fontisan shaping (own GSUB/GPOS engine) + vertical `vert`/`vrt2` substitution (`vertical_fonts` tests) + `ARO-RENDERER-001` missing-glyph diagnostics | Covered by Fontisan shaping and Arrolio renderer diagnostics/tests |
| Ruby / kenten / warichu / mojikumi / shatai / grid | DesignCraft and existing Arrolio vertical model | Arrolio annotation lanes and vertical engine (arrolio-rs#188) | Existing Arrolio specs; DesignCraft port tracked separately |
| Fixtures | `vertical_writing.fo`, `PDFVert.fo`, `page-number_japanese_issue7.xml` | Committed under `tests/fixtures/fop/` with origin README; `tests/fixtures/golden/fop_pdfvert.json` pins PSM/PPS/PDF SHA-256 | All three fixtures compile with typed diagnostics; page-number and PDFVert layout/PDF goldens green |

## Page-number format tokens

`PageNumberFormat` recognizes `1` (decimal), zero-padded tokens such as
`001`, `一` (Japanese kanji, FOP fork semantics), `i`/`I` (roman) and
`a`/`A` (alphabetic). Unsupported tokens emit `ARO-FO-002` in the FO front
end and fall back to decimal in the engine.
