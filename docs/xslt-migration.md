# Java-free XSLT → XSL-FO → PDF migration

Status: wave-2 (2027-01-01). Tracks issue arrolio-rs#193 and mn2pdf#503.

## What changes

The legacy Metanorma PDF path runs an XSLT processor (Saxon) and an XSL-FO
formatter (Apache FOP / mn2pdf) on a JVM. The Arrolio path keeps the same
flavor XSL stylesheets as pure source data and runs the same stages in Rust:

```
presentation XML
  → XSLT transform (moxml / libleptris XSLT)        `arrolio xslt` or `arrolio fo-pdf --stylesheet`
  → XSL-FO 1.1 XML (with fox:/pdf:/axf: extensions) `arrolio fo` / `arrolio fo-pdf`
  → FO frontend → LayoutSpec → PSM → PPS
  → eikogram-pdf writer/conformance/prepress
  → PDF (PDF 2.0, PDF/A-4, PDF/UA-2, WTPDF; PDF/X via eikogram prepress)
```

No Java process, no Saxon, and no FOP JVM is started anywhere in the
production path. The upstream Java and XSL sources remain preserved in their
repositories as reference and parity oracles. CSA flavors are explicitly out
of scope for the first migration wave.

## Rust API

```rust
use std::collections::BTreeMap;
use arrolio::fo_pdf::FoRenderOptions;
use arrolio::xslt::render_xslt_pdf;

let mut params = BTreeMap::new();
params.insert("lang".to_string(), "en".to_string());
let (transformed, report) =
    render_xslt_pdf(presentation_xml, stylesheet_xsl, &params, &FoRenderOptions::default())?;
// transformed.output: XSL-FO XML
// report.bytes: PDF bytes; report.psm/report.pps: canonical layouts
```

`arrolio::xslt::transform` returns the intermediate XSL-FO XML without
layout, so the transform and layout layers can be compared independently
against frozen FOP/Saxon oracle snapshots.

## CLI

```sh
# Transform only (inspect/compare the FO layer)
arrolio xslt input.xml --stylesheet flavor.xsl -o out.fo --param lang=en

# Transform + layout + PDF in one command (no JVM)
arrolio fo-pdf input.xml --stylesheet flavor.xsl -o out.pdf \
  --base-dir build --font-dir "$HOME/.fontist/fonts" \
  --profile pdfa4 --metadata title="Edition" --metadata lang=en \
  --events out.events.jsonl --manifest out.manifest.json
```

`--param name=value` sets top-level `<xsl:param>` values. `fo-pdf` accepts the
same options as for pre-generated FO (`--profile`, `--base-dir`, `--font-dir`,
`--font name=path`, `--page-master`, `--metadata`, `--icc-profile`,
`--output-condition`, `--metadata-date`, `--events`, `--manifest`).

## C ABI / bindings

- `arrolio_xslt_transform(xml, stylesheet, params_json, out)`
- `arrolio_render_xslt_pdf(xml, stylesheet, params_json, options_json, out)`
- `arrolio_render_xslt_pdf_report(xml, stylesheet, params_json, options_json, out)`
- Ruby native: `Arrolio::Native._xslt_transform`, `._render_xslt_pdf`,
  `._render_xslt_pdf_report` (public `Arrolio::Native.xslt_transform`,
  `.render_xslt_pdf`, `.render_xslt_pdf_report`).
- Python: `arrolio.xslt_transform`, `arrolio.render_xslt_pdf`,
  `arrolio.render_xslt_pdf_report`.
- WebAssembly: `xslt_transform`, `render_xslt_pdf`, `render_xslt_pdf_report`
  exported by arrolio/wasm and wrapped by the `arrolio` TypeScript package
  (`xsltTransform`, `renderXsltPdf`, `renderXsltPdfReport`).

## Stylesheet normalization

`arrolio::xslt::normalize_stylesheet` applies in-memory compatibility
rewrites before compilation; source XSL files are never modified:

- scalar `xsl:param` text defaults become `select="'value'"` (libleptris
  emits content-param defaults at the call site instead of binding them);
- `<xsl:variable><xsl:number .../></xsl:variable>` becomes a `count()`
  select expression (libleptris yields an empty variable for `xsl:number`
  content);
- static-path and conditional-path `xalan:evaluate` calls become direct
  selections or `exsl:node-set` of the assembled path variable;
- Xalan `redirect:write` scratch roundtrips read back through
  `document($filevar)` become `exsl:node-set($source)`;
- top-level globals are reordered so self-contained variables are
  evaluated before variables whose content calls templates that reference
  them (libleptris evaluates globals sequentially and returns empty
  placeholders for forward references);
- `xalan:nodeset`/`xalan:tokenize` map to `exsl:node-set`/`str:tokenize`,
  with EXSLT/str namespaces injected at compile time.

## Flavor extension shim

The non-CSA flavor XSL stylesheets use a small set of Java helpers and
extension registrations. On native targets the Rust shim is registered on
the moxml `ExtensionFunctions` API (`moxml::extension`); on wasm32 the same
helper table is registered directly on the `leptris::xslt::Stylesheet`
extension-function API (moxml's XSLT module is native-only, while the
libleptris XSLT engine is linked into the wasm build):

- string/regex helpers (Java lookarounds and `\h`/`\v` handled by
  `fancy-regex`): `java:replaceAll`, `java:matches`, `java:toUpperCase`,
  `java:toLowerCase`, `java:trim`, `java:endsWith`, `java:startsWith`,
  `java:java.lang.String.new`;
- `Character`/`Integer` helpers (`toUpperCase`, `toLowerCase`,
  `isUpperCase`, `isLowerCase`, `toChars`, `parseInt`);
- Date/File/Image/Base64/Util helpers used by the Metanorma FOP styles:
  `java.util.Date.new`/`java:getTime`, `java.io.File.new`,
  `java:exists`, `java:toPath`, `java.nio.file.Files.deleteIfExists`,
  `ImageIO.read` + `getWidth`/`getHeight`, `ImageUtils.getImageScale`/
  `getImageWidth`/`convertWebPtoPNG`, `Base64.getDecoder`/`decode`,
  `ByteArrayInputStream.new`, `Util.getFilenameFromPath`/`unescape`/
  `getURIFromPath`/`getStringWidth`/`getStringWidthByFontSize`/
  `syntaxHighlight`/`parseCSS`;
- per-render Variables state:
  `java:org.metanorma.fop.global.Variables.getVariable` and `.setVariable`
  share a map created for one transform and dropped with it
  (`getVariable('num')` defaults to `1`, matching mn2pdf's Java helper; no
  state leaks across documents or threads);
- FOP `fox:`/`pdf:` and Antenna House `axf:` output extensions mapped by
  Arrolio's FO front end and AXF catalog (186 entries; unsupported constructs
  emit typed diagnostics, never silent drops).

Known upstream libleptris limitations (reported to the leptris team, tracked
for the flavor parity gate):

- absolute XPath paths evaluated inside an `exsl:node-set($rtf)` context
  resolve against the original source document instead of the RTF fragment,
  so ISO-derived flavor styles process sections from the pre-`updateXML` XML
  (duplicated term definitions/preferred text and dropped content tables);
- an `xsl:variable` nested inside an RTF variable whose content calls a
  named template emitting multiple sibling nodes truncates the outer
  variable content (or loops in minimal cases), which drops table bodies in
  the ISO table template;
- single-page-master FO layout, font matching and space-advance differences
  affect window/accessibility PDF parity even when the FO layer matches.

XSL files remain the input source contract: Arrolio does not rewrite or
vendor flavor logic into the core engine or gem.

## Parity workflow

1. Freeze FOP/Saxon oracle snapshots for the non-CSA flavors (OIML, EVS, ELF,
   WMO, IALA) at the transform (FO) and layout (PDF) layers.
2. Compare the FO layer canonically (XML normalization + namespace/attribute
   ordering) and the PDF layer via the normalized golden manifest
   (`--manifest`, see `docs/fo-pdf-api.md`) plus text/geometry/visual diffs.
3. Keep `mn2pdf` Java implementation and XSL sources available for rollback
   until all target flavor parity gates pass; remove the Java invocation from
   production and CI in the same switch.
