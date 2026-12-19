# Arrolio language grammars (PARG / Parsanol)

Every Arrolio language is defined as a [PARG](https://github.com/parsanol/parsanol-rs)
grammar (`grammar Name version "x" edition 2`, PARG edition 2) compiled to a
sealed artifact; runtimes parse through `parsanol::PargArtifact` (Rust) or
`Parsanol::PARG::Artifact` (Ruby). The grammar is the single syntax
authority — no hand-written lexers or parsers.

| grammar | artifact | language |
|---|---|---|
| `arrolio-model.parg` | `artifacts/arrolio-model.json` | shared Arrolio model language: LayoutSpec (`layoutspec`, "loom"), PSM (`psm`) and PPS (`pps`) textual projections (`docs/language.md`) |

## Workflow

```bash
# 1. Test the grammar source against its embedded accept/reject suite
parsanol parg test crates/arrolio/grammars/arrolio-model.parg

# 2. Bake the sealed artifact the crate embeds (include_str!)
parsanol parg compile crates/arrolio/grammars/arrolio-model.parg \
  -o crates/arrolio/grammars/artifacts/arrolio-model.json
```

Baked with `parsanol` 1.8.18.0 (Ruby CLI). The artifact is checksummed: the
Rust runtime (`parsanol` 1.8.17) verifies the envelope at load and replays
the embedded suite in `tests/grammar.rs`.

## Rules of the road

- The grammar captures a tree (`as` captures) and the runtime decodes it
  into the model AST; the printer stays in the runtime and round-trips
  (`parse(print(model)) == model`).
- Single captures flatten to objects, repeated captures to arrays; the
  decoder handles both shapes (see `crates/arrolio/src/language/syntax.rs`).
- Never edit the artifact by hand — edit the `.parg` source and re-bake.
- Keep `.parg` and artifact in the same commit; CI verifies the embedded
  suite and the artifact checksum.
