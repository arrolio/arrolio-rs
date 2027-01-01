# arrolio/wasm

WebAssembly bindings for the Arrolio paged-media engine: PSM/PPS layout,
diagnostics, content conversion, PDF/SVG/HTML/EPUB rendering through the
same Rust core as the arrolio CLI, C ABI, Python and Ruby runtimes.

- Specifications (RS 1000–1004): https://www.arrolio.org/docs/
- TypeScript wrapper with typed options and Node loaders:
  https://github.com/arrolio/arrolio-ts

## Install

```sh
npm install arrolio
```

## Usage (browser / bundler)

```js
import init, { layout_json, render_pdf } from "arrolio/wasm";

await init();
const layout = layout_json(xml, flavorDir, JSON.stringify({ metadata: { lang: "en" } }));
const pdf = render_pdf(xml, flavorDir, null); // Uint8Array
```

## Usage (Node)

Node does not serve the `.wasm` file by package path, so the default
`init()` cannot fetch it. Use `initSync` with pre-read bytes:

```js
import { initSync, layout_json, render_pdf } from "arrolio/wasm";
import { readFileSync } from "node:fs";

initSync({ module: readFileSync("./node_modules/arrolio/wasm/arrolio_bg.wasm") });
```

In WebAssembly there is no filesystem, so the flavor configuration is
passed as in-memory text in the options object:

```js
const options = JSON.stringify({
  flavor: {
    name: "sample",
    layout_spec: readFileSync("layout_spec.yml", "utf8"),
    adapter_rules: readFileSync("adapter_rules.yml", "utf8"),
    flow_rules: readFileSync("flow_rules.yml", "utf8"),
  },
});
const layout = layout_json(xml, "", options);
```

## Exports

| function | returns |
| --- | --- |
| `version()` | engine version string |
| `layout_json(xml, flavorDir, optionsJson?)` | canonical PSM `layout.json` |
| `pps_json(xml, flavorDir, optionsJson?)` | canonical PPS artifact |
| `diagnostics_json(xml, flavorDir, optionsJson?)` | canonical `diagnostics.json` |
| `content_json(xml, flavorDir, optionsJson?)` | canonical `content.json` |
| `render_pdf(xml, flavorDir, optionsJson?)` | PDF bytes (`Uint8Array`) |
| `render_svg_pages(xml, flavorDir, optionsJson?)` | SVG preview strings |
| `render_html(xml, flavorDir, optionsJson?)` | fixed-layout HTML5 |
| `render_epub(xml, flavorDir, optionsJson?)` | fixed-layout EPUB bytes |
| `validate_json(text)` | `{ schema, schema_version, kind }` JSON |
| `detect_dialect(text)` | `psm` / `pps` / `layoutspec` |
| `format_model_language(text)` | canonical printed model language |
| `xslt_transform(xml, stylesheet, paramsJson?)` | XSL-FO output of an XSLT 1.0 transform |
| `render_xslt_pdf(xml, stylesheet, paramsJson?, optionsJson?)` | PDF bytes from XSLT → XSL-FO → PDF |
| `render_xslt_pdf_report(xml, stylesheet, paramsJson?, optionsJson?)` | canonical JSON transform report |

`optionsJson` is an optional JSON object: `input_path`, `extra_image_dirs`,
`logo_path`, `strict`, `max_passes`, `metadata`, `conformance`, `flavor`.

License: BSD-2-Clause.

## XSLT

`xslt_transform` and the `render_xslt_pdf*` pair run the Metanorma Java-free
XSLT path inside the wasm module. `paramsJson` is an optional JSON object of
string-valued top-level `xsl:param` overrides; the Java/Xalan helper shim
(`java:replaceAll`, `java:toUpperCase`, Variables state, ImageIO/Base64
helpers) is registered per transform and dropped with it. `optionsJson` uses
the same fields as the FO pipeline (`metadata`, `profile`, `emit_layout_stream`).
