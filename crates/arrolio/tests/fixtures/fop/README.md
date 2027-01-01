# FOP fork vertical/CJK fixtures

Reference fixtures copied verbatim from the Metanorma fork of Apache FOP
(`metanorma/xmlgraphics-fop`, Apache License 2.0) as the parity corpus for
Arrolio's FOP vertical/CJK port (arrolio-rs#190). The source repository stays
the canonical reference; files here are unmodified test fixtures with their
original license headers.

| File | Origin in `metanorma/xmlgraphics-fop` | Feature |
|---|---|---|
| `page-number_japanese_issue7.xml` | `fop/test/layoutengine/standard-testcases/page-number_japanese_issue7.xml` | Japanese page numbers (`format="一"`, `initial-page-number="20"`) — Metanorma fork issue #7 |
| `PDFVert.fo` | `fop-core/src/test/resources/org/apache/fop/render/pdf/PDFVert.fo` | Vertical writing sample with Japanese page numbers and citations |
| `vertical_writing.fo` | `fop/examples/fo/japanese/vertical_writing.fo` | Vertical writing example updated for page numbers (issue #2) |

Port ledger:

- Japanese numerals: `JapaneseToNumbers.numToWord` semantics ported to
  `arrolio::numerals::japanese_numeral`; `format="一"` and the other XSL-FO
  page-number format tokens are wired through the FO front end to the engine.
- Glyph substitution / missing-glyph fix (`GlyphSubstitutionTable`, fork #98 /
  PR #99): covered by Fontisan shaping and renderer diagnostics.
- Vertical layout from `7d3c1094b`: Arrolio's own vertical engine
  (`WritingMode`, `vmtx`/`VORG`, ruby/kenten/warichu/mojikumi/shatai, grid)
  is the implementation target; these fixtures anchor parity regression.
