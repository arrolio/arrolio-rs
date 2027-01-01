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
  `._render_xslt_pdf_report`.

## Flavor extension shim

The non-CSA flavor XSL stylesheets use a small set of Java helpers and
extension registrations. The Rust shim is implemented on the moxml
`ExtensionFunctions` API (`moxml::extension`):

- EXSLT node-set mapping: `normalize_stylesheet` rewrites legacy
  `xalan:nodeset`/`xalan:tokenize` calls to `exsl:node-set`/`str:tokenize`
  and injects the EXSLT namespaces at compile time (the source XSL files are
  untouched);
- Java helper functions registered per transform: `java:replaceAll`,
  `java:matches`, `java:toUpperCase`, `java:toLowerCase`, `java:trim`,
  `java:endsWith`, `java:startsWith` and `java:java.lang.String.new`;
- per-render Variables state: `java:org.metanorma.fop.global.Variables.getVariable`
  and `.setVariable` use a map created inside each transform's
  `ExtensionFunctions` registry and dropped with it (`getVariable('num')`
  defaults to `1`, matching mn2pdf's Java helper; no state leaks across
  documents or threads);
- FOP `fox:`/`pdf:` and Antenna House `axf:` output extensions mapped by
  Arrolio's FO front end and AXF catalog (186 entries; unsupported constructs
  emit typed diagnostics, never silent drops).

Known upstream limitation: libleptris's XSLT match-pattern evaluation does
not currently resolve top-level stylesheet variables referenced in pattern
predicates (for example IALA's `match="mn:sections[$iala_is_rescirc]"`), so
composite flavor parity for such stylesheets waits on the leptris XSLT
change; single-stylesheet transforms and the extension helpers above are
covered by tests.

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
