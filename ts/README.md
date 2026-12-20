# arrolio-ts

TypeScript runtime for the Arrolio paged-media engine over
`@arrolio/wasm`: checksum-verified wasm loading plus camelCase helpers for
layout, diagnostics and PDF/SVG/HTML/EPUB rendering.

```ts
import { readFileSync } from "node:fs";
import { initArrolio, layoutJson, renderPdf } from "arrolio-ts";

// Verify the wasm artifact's SHA-256 before initialising.
const bytes = readFileSync("./node_modules/@arrolio/wasm/arrolio_bg.wasm");
await initArrolio(bytes, "<sha256 hex>");

const options = JSON.stringify({
  flavor: {
    name: "sample",
    layout_spec: readFileSync("layout_spec.yml", "utf8"),
    adapter_rules: readFileSync("adapter_rules.yml", "utf8"),
    flow_rules: readFileSync("flow_rules.yml", "utf8"),
  },
});
const layout = layoutJson(xml, "", options);
const pdf = renderPdf(xml, "", options); // Uint8Array
```

Exports: `initArrolio`, `sha256Hex`, `ArrolioChecksumError`, `version`,
`layoutJson`, `ppsJson`, `diagnosticsJson`, `contentJson`, `renderPdf`,
`renderSvgPages`, `renderHtml`, `renderEpub`, `validateJson`,
`detectDialect`, `formatModelLanguage`.

License: BSD-2-Clause.
