# arrolio-rs

Rust implementation of **Arrolio**, a model-centric paged-media engine.

Arrolio turns a semantic document (Content) plus a typed layout language
(LayoutSpec) into a **Paged Stream Model (PSM)**, lowers that to a **Page
Presentation Stream (PPS)**, and renders it to PDF 2.0 (via eikogram-pdf),
SVG (via eikogram), HTML/EPUB, or IDML export.

- Design set: https://github.com/arrolio/design (docs 00–14)
- Specifications (RS 1000–1004): https://www.arrolio.org/docs/
- Rust API reference (docs.rs): https://docs.rs/arrolio
- Ruby reference implementation / oracle: https://github.com/arrolio/arrolio-ruby
- Runtimes: Ruby gem (https://github.com/arrolio/arrolio), Python
  (https://github.com/arrolio/arrolio-py), TypeScript
  (https://github.com/arrolio/arrolio-ts)
- Website: https://www.arrolio.org

## One crate, modules inside

`arrolio` is a single core crate. Models, engine, text, front ends and
renderers are **modules** of `arrolio`, not separate crates — the same shape
as a typical Rust typesetting library, with boundary crates added only when a
concrete need appears (e.g. a `cdylib` for Ruby/Python/WASM bindings, or a
CLI binary).

| Module | Responsibility |
|---|---|
| `arrolio::content` | Content: blocks, inlines, anchored annotations, layers, hierarchy, publication |
| `arrolio::layoutspec` | LayoutSpec: page masters, rules, streams, lanes, generated content; selector grammar |
| `arrolio::psm` | Paged Stream Model: pages → regions → boxes → lines → runs, streams/fragments, anchors, structure, placed annotations |
| `arrolio::pps` | Page Presentation Stream: Draw/GlyphText/marked-content/annotation ops |
| `arrolio::diagnostics` | `Diagnostic`, severity/stage, stable diagnostic code registry |
| `arrolio::registry` | Open registries (CHAM annotation kinds) |
| `arrolio::canonical` | Deterministic canonical JSON |
| `arrolio::facade` | High-level pipeline facade and canonical JSON artifacts |

Engine, text, front ends and renderers arrive as additional modules (see the
issue tracker).

## Models first (current status)

The shared JSON Schemas and fixtures live in `schemas/` (copied from
`arrolio/arrolio`). The `arrolio` crate implements every model type with
`serde`, validates every valid fixture against its schema, rejects every
invalid fixture, and round-trips all fixtures canonically.

```bash
cargo test
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
```

```rust
use arrolio::content::Content;
use arrolio::psm::LayoutDocument;

let content: Content = serde_json::from_str(&std::fs::read_to_string("schemas/fixtures/content/valid-cham.json")?)?;
let psm: LayoutDocument = serde_json::from_str(&std::fs::read_to_string("schemas/fixtures/psm/valid-minimal.json")?)?;
let canonical = arrolio::canonical_json(&psm)?;
```

The PSM and PPS models also have human-readable textual languages
(`arrolio::language`, documented in [docs/language.md](docs/language.md)).
The syntax is defined by the PARG grammar
`crates/arrolio/grammars/arrolio-model.parg` and parsed through its sealed
artifact (`crates/arrolio/grammars/artifacts/arrolio-model.json`) with
`parsanol::PargArtifact`:

```rust
use arrolio::language::{parse_psm, print_psm};

let source = print_psm(&psm)?;          // canonical PSM source
let parsed = parse_psm(&source)?;       // == psm
```

## CLI and facade

The crate builds an `arrolio` binary (std-only argument parsing, no extra
dependencies) and exposes the `arrolio::facade` module that composes the
pipeline from content + LayoutSpec through PSM and PPS to canonical JSON
artifacts.

```bash
# Render flavor XML input to PDF, SVG preview pages, fixed-layout HTML or EPUB
cargo run --bin arrolio -- render --flavor path/to/flavor input.xml -o out.pdf
cargo run --bin arrolio -- render --flavor path/to/flavor input.xml \
  --format svg -o preview.svg
cargo run --bin arrolio -- render --flavor path/to/flavor input.xml \
  --format html -o out.html
cargo run --bin arrolio -- render --flavor path/to/flavor input.xml \
  --format epub -o out.epub

# Dump the Paged Stream Model, diagnostics and PPS artifacts
cargo run --bin arrolio -- layout --flavor path/to/flavor input.xml \
  -o layout.json --diagnostics diagnostics.json --pps page.pps.json

# Lower a PSM layout.json to the PPS artifact
cargo run --bin arrolio -- pps layout.json -o pps.json

# Structurally diff two JSON artifacts (exit 0 equal, 1 different, 2 error)
cargo run --bin arrolio -- diff expected.json actual.json

# Front ends and content adapters
cargo run --bin arrolio -- css style.css -o layoutspec.json
cargo run --bin arrolio -- fo document.fo -o layoutspec.json
cargo run --bin arrolio -- fo-pdf document.fo -o out.pdf \
  --base-dir build --font-dir fonts --profile pdf --events events.jsonl
cargo run --bin arrolio -- xslt document.xml --stylesheet flavor.xsl -o document.fo
cargo run --bin arrolio -- fo-pdf document.xml --stylesheet flavor.xsl -o out.pdf \
  --base-dir build --font-dir fonts --profile pdfa4
cargo run --bin arrolio -- cham cham.json -o content.json

# Model-language canonicalization and validation
cargo run --bin arrolio -- fmt document.psm
cargo run --bin arrolio -- validate layout.json
```

With `--format svg`, a single-page document writes one SVG document; a
multi-page document writes one file per page named `<output>.p<N>.svg` when
`-o` is given and concatenates the SVG documents on stdout otherwise.
`--format html` and `--format epub` emit fixed-layout documents from the PSM
page geometry; `--format pdf` (the default) keeps the `--conformance`
profiles.

All JSON artifacts are canonical (sorted keys), newline-terminated and
match the versioned schemas in `schemas/`. Diagnostics are summarized on
stderr, and exit codes distinguish success (`0`), runtime/I/O errors (`1`)
and usage/validation errors (`2`). Run `arrolio --help` for the full
command list.

```rust
use arrolio::facade;
use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content_model::Metadata;

let pipeline = ConfigDrivenPipeline::new("path/to/flavor")?;
let output = facade::layout_flavor(xml, &pipeline, &Metadata::new())?;
let layout_json = output.layout_json()?;       // canonical layout.json
let diagnostics_json = output.diagnostics_json()?;
let pps_json = output.pps_json()?;
let pdf = facade::render_pdf(&xml, &pipeline, &Metadata::new())?;
```

## Differential harness (Ruby oracle)

`arrolio::harness::differential` compares Rust-emitted JSON artifacts with
Ruby reference artifacts after JSON canonicalization (key order and
whitespace never count as differences):

- `differential_report(ours_dir, oracle_dir)` returns a typed
  `DifferentialReport` with per-artifact `DiffResult`s for `layout.json`
  (required), optional `pps.json` (or `page-1.pps.json`) and optional
  `diagnostics/diagnostics.json` (or `diagnostics.json`).
- `compare_json_text(expected, actual)` and `compare_layout_json` diff two
  JSON artifact texts directly.
- The `arrolio diff EXPECTED ACTUAL` CLI prints the same JSON-pointer
  differences and exits 0 (equal), 1 (different) or 2 (unreadable/invalid
  JSON).

To compare the Rust golden suite against the Ruby reference:

```bash
# In the Ruby reference checkout
bundle exec ruby scripts/layout_golden.rb
# writes spec/fixtures/golden/layout.json and page-1.pps.json

# In arrolio-rs
ARROLIO_ORACLE_DIR=/path/to/spec/fixtures/golden \
  cargo test --test differential_harness -- --ignored
```

Without `ARROLIO_ORACLE_DIR` the oracle test returns early, so CI never
needs the Ruby checkout.

## Performance evidence

`tests/performance_budget.rs` gates the engine on every CI run (a 100-page
document laid out, lowered to PPS and rendered twice within a 120 s budget).
For numbers, the `benchmark` example times one document end to end and prints
a JSON object with stable fields — pages, output sizes and per-stage timings
(min/median/p95/max/mean ms over `--runs` repetitions after one warm-up pass):

```bash
cargo run --release -p arrolio --example benchmark -- \
  crates/arrolio/tests/fixtures/sample.xml crates/arrolio/tests/fixtures/flavors/sample \
  --runs 5 --json benchmark.json
```

The `Benchmark (sample document)` CI job runs it on the sample fixture on
every change, checks the JSON and a coarse regression budget (median PDF
render under 5 s), and uploads `benchmark.json` as a build artifact; the
performance page on https://www.arrolio.org/performance/ cites the command.

## Bindings and precompiled packages

- `arrolio::ffi` is the shared JSON-level binding layer. The `ruby` cargo
  feature adds magnus bindings consumed by `arrolio/arrolio`; the `wasm`
  feature adds wasm-bindgen exports bundled into the bare `arrolio` npm package.
- `crates/arrolio-ffi` builds the `libarrolio` C ABI cdylib with
  `include/arrolio.h` (one-shot functions and an opaque `ArrolioPipeline`
  session handle); `arrolio/arrolio-py` wraps it through ctypes.
- `release-binary.yml` attaches the CLI, cdylib and header per platform to
  `arrolio-v*` releases; `wasm-publish.yml` builds and smokes wasm for the `arrolio` npm package;
  `release-plz.toml` opens release PRs on `main`. The `arrolio` binary is
  built with cargo-auditable, so its dependency manifest can be audited from
  a downloaded asset: `cargo audit bin arrolio` (install `cargo-audit`).
- Native artifacts link libleptris statically via
  `.github/scripts/build-libleptris-static.sh`, so no system libleptris is
  needed at install or run time.

## Standing rules

- **Model-centric**: the model is the contract; every syntax (JSON, PSM/PPS
  languages, XSL-FO, CSS Paged Media, IDML) is a projection into it.
- **No silent drops**: an inexpressible construct emits a typed diagnostic
  from `schemas/diagnostic-codes.json`.
- **Determinism**: sorted-key canonical JSON, stable ids, byte-identical
  output.
- All changes via PR (never commit/push `main` or tags); no AI attribution.

## License

BSD-2-Clause. See [LICENSE](LICENSE).
