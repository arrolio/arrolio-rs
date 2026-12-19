# Contributing to arrolio-rs

## Workflow

1. Every change lands through a pull request. Never commit or push directly to
   `main`; never push tags.
2. Run `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`,
   and `cargo test` before opening the PR.
3. Keep the model contract (`schemas/`) and the Rust model in sync. If a
   schema changes, update the fixtures and the round-trip tests in the same PR.

## Design rules

- **Model-centric**: the model is the contract. Every syntax (JSON, PSM/PPS
  text languages, XSL-FO, CSS Paged Media, IDML) compiles into the model; the
  engine never interprets a foreign syntax.
- **No silent drops**: an unsupported construct emits a typed diagnostic with
  a code from `schemas/diagnostic-codes.json`.
- **Deterministic**: sorted-key canonical JSON, stable ids, byte-identical
  output for the same input.
- **No doubles in tests**: use real model values, not mocks.
- **Conventional commits**; no AI attribution trailers.

## Issue tracker

The Rust implementation issues live in this repository. The architecture
design set and the M0–M6 milestone issues live in
[arrolio/design](https://github.com/arrolio/design).
