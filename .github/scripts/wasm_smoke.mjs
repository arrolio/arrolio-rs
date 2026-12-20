// Node smoke test for the wasm-pack build of arrolio (target web).
//
// Usage: node .github/scripts/wasm_smoke.mjs [wasm-dir]
//
// Expects the wasm-pack output (arrolio.js, arrolio_bg.wasm) in
// [wasm-dir] (default: wasm). The flavor configuration is supplied as
// in-memory text through the `flavor` option so no filesystem access is
// needed inside the WebAssembly module.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

function assert(condition, message) {
  if (!condition) {
    throw new Error(message);
  }
}

const root = process.cwd();
const wasmDir = resolve(root, process.argv[2] ?? "wasm");
const pkg = await import(pathToFileURL(join(wasmDir, "arrolio.js")).href);
pkg.initSync({ module: readFileSync(join(wasmDir, "arrolio_bg.wasm")) });

const flavorDir = join(root, "crates/arrolio/tests/fixtures/flavors/sample");
const readFlavor = (name) => readFileSync(join(flavorDir, name), "utf8");
const options = JSON.stringify({
  flavor: {
    name: "sample",
    layout_spec: readFlavor("layout_spec.yml"),
    adapter_rules: readFlavor("adapter_rules.yml"),
    flow_rules: readFlavor("flow_rules.yml"),
  },
});
const xml = readFileSync(
  join(root, "crates/arrolio/tests/fixtures/sample.xml"),
  "utf8",
);

const version = pkg.version();
assert(version.length > 0, "version is empty");

const layout = pkg.layout_json(xml, "", options);
assert(
  layout.includes('"arrolio.psm"'),
  "layout_json did not return an arrolio.psm document",
);

const pps = pkg.pps_json(xml, "", options);
assert(pps.length > 0, "pps_json returned no output");

const diagnostics = pkg.diagnostics_json(xml, "", options);
assert(diagnostics.includes("arrolio.diagnostics"), "diagnostics schema missing");

const content = pkg.content_json(xml, "", options);
assert(content.includes("arrolio.content"), "content_json schema missing");

const pdf = pkg.render_pdf(xml, "", options);
assert(pdf instanceof Uint8Array, "render_pdf did not return bytes");
const pdfHeader = Buffer.from(pdf.subarray(0, 5)).toString("latin1");
assert(pdfHeader === "%PDF-", `PDF header missing: ${pdfHeader}`);

const svgs = pkg.render_svg_pages(xml, "", options);
assert(Array.isArray(svgs) && svgs.length > 0, "render_svg_pages returned no pages");
assert(svgs[0].includes("<svg"), "SVG page lacks an <svg> element");

const html = pkg.render_html(xml, "", options);
assert(html.includes("<html"), "render_html did not return HTML");

const epub = pkg.render_epub(xml, "", options);
assert(epub instanceof Uint8Array && epub.length > 4, "render_epub returned no bytes");
const epubHeader = Buffer.from(epub.subarray(0, 2)).toString("latin1");
assert(epubHeader === "PK", `EPUB is not a ZIP archive: ${epubHeader}`);

const summary = pkg.validate_json(
  JSON.stringify({
    schema: "arrolio.content",
    schema_version: "0.1.0",
    meta: {},
    body: [],
  }),
);
assert(summary.includes('"kind":"content"'), "validate_json summary wrong");

assert(pkg.detect_dialect("psm\n") === "psm", "detect_dialect returned wrong dialect");

let failed = false;
try {
  pkg.layout_json(xml, "/nonexistent/arrolio-flavor", null);
} catch (error) {
  failed = true;
}
assert(failed, "layout_json did not error on a missing flavor");

console.log(
  `wasm smoke ok: arrolio ${version}, pdf ${pdf.length} bytes, ` +
    `${svgs.length} svg page(s), epub ${epub.length} bytes`,
);
