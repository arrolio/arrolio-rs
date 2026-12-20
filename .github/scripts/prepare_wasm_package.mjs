// Reshapes a wasm-pack output directory into the @arrolio/wasm npm package.
//
// Usage: node .github/scripts/prepare_wasm_package.mjs [wasm-dir] [crate] [readme]
import { copyFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const wasmDir = process.argv[2] ?? "wasm";
const crate = process.argv[3] ?? "arrolio";
const readme = process.argv[4] ?? "tools/wasm-README.md";

const pkgPath = join(wasmDir, "package.json");
const pkg = JSON.parse(readFileSync(pkgPath, "utf8"));
pkg.name = "@arrolio/wasm";
pkg.description = "Arrolio paged-media engine — WebAssembly bindings";
pkg.repository = { type: "git", url: "https://github.com/arrolio/arrolio-rs" };
pkg.keywords = ["paged-media", "layout", "pdf", "typesetting", "wasm", "rust"];
pkg.license = "BSD-2-Clause";
pkg.files = [
  `${crate}_bg.wasm`,
  `${crate}_bg.wasm.d.ts`,
  `${crate}.js`,
  `${crate}.d.ts`,
  "README.md",
];
delete pkg.main;
pkg.module = `${crate}.js`;
pkg.types = `${crate}.d.ts`;
pkg.exports = {
  ".": { types: `./${crate}.d.ts`, default: `./${crate}.js` },
  "./package.json": "./package.json",
};
writeFileSync(pkgPath, `${JSON.stringify(pkg, null, 2)}\n`);

// Node has no fetch for package paths: document initSync with pre-read
// bytes at the top of the d.ts.
const dtsPath = join(wasmDir, `${crate}.d.ts`);
const banner = [
  "// Node usage: the default init fetches the wasm next to the module,",
  "// which Node does not serve; use initSync with pre-read bytes:",
  `//   import { initSync } from "./${crate}.js";`,
  '//   import { readFileSync } from "node:fs";',
  `//   initSync({ module: readFileSync("./${crate}_bg.wasm") });`,
  "// The async bootstrap is the DEFAULT export (__wbg_init): Promise<InitOutput>.",
  "// Pass the flavor configuration in memory via options.flavor (no filesystem in wasm).",
].join("\n");
const dts = readFileSync(dtsPath, "utf8");
if (!dts.startsWith("// Node usage")) {
  writeFileSync(dtsPath, `${banner}\n${dts}`);
}

if (existsSync(readme)) {
  copyFileSync(readme, join(wasmDir, "README.md"));
}

console.log(`prepared @arrolio/wasm in ${wasmDir}`);
