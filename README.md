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
