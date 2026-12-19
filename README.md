# arrolio-rs

Rust implementation of **Arrolio**, a model-centric paged-media engine.

Arrolio turns a semantic document (Content) plus a typed layout language
(LayoutSpec) into a **Paged Stream Model (PSM)**, lowers that to a **Page
Presentation Stream (PPS)**, and renders it to PDF 2.0 (via claricle-pdf),
SVG (via eikogram), HTML/EPUB, or IDML export.

- Design set: https://github.com/arrolio/design (docs 00–14)
- Ruby reference implementation / oracle: https://github.com/arrolio/arrolio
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
# Render flavor XML input to PDF
cargo run --bin arrolio -- render --flavor path/to/flavor input.xml -o out.pdf

# Dump the Paged Stream Model, diagnostics and PPS artifacts
cargo run --bin arrolio -- layout --flavor path/to/flavor input.xml \
  -o layout.json --diagnostics diagnostics.json --pps page.pps.json

# Front ends and content adapters
cargo run --bin arrolio -- css style.css -o layoutspec.json
cargo run --bin arrolio -- fo document.fo -o layoutspec.json
cargo run --bin arrolio -- cham cham.json -o content.json

# Model-language canonicalization and validation
cargo run --bin arrolio -- fmt document.psm
cargo run --bin arrolio -- validate layout.json
```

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
