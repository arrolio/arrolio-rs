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
[arrolio/design](https://github.com/arrolio/design). The language
specifications (RS 1000–1004) live in
[arrolio/docs](https://github.com/arrolio/docs) and are published at
https://www.arrolio.org/docs/.

## Releases and precompiled packages

- **Version bumps**: release-plz opens a release PR when a version bump is
  warranted; merging that PR publishes `arrolio` to crates.io (version
  numbers are the owner's decision).
- **Release artifacts**: a GitHub release tagged `arrolio-v<version>` (from
  release-plz) fires `release-binary.yml` (CLI + C ABI cdylib + header) and
  `wasm-publish.yml` builds and smokes wasm for the combined `arrolio` npm package.
  The Python runtime (`arrolio/arrolio-python`), the TypeScript runtime
  (`arrolio/arrolio-ts`) and the Ruby gem (`arrolio/arrolio`) each live in
  their own repository with their own build/publish workflows; the single bare-name
  `arrolio` npm package (TypeScript wrapper plus bundled wasm) is published from
  `arrolio/arrolio-ts`.
- **libleptris**: every native artifact links libleptris statically through
  `.github/scripts/build-libleptris-static.sh` (pinned `LEPTRIS_REF`), so
  no system libleptris is needed at install/run time. The wasm build
  compiles the pinned libleptris source in (`LEPTRIS_SRC_PATH`), uses
  Emscripten SDK 3.1.50 for the vendored yeptris build, and supplies
  `.github/wasm-shim/unistd.h` for the leptris wasm shim.
- **Other runtimes**: the Ruby gem lives in `arrolio/arrolio`
  (`.github/workflows/gem-build.yml` / `release.yml`, `oxidize-rb/cross-gem`
  with `.github/scripts/build-libleptris-static.sh` as the container
  `pre-script`); Python wheels in `arrolio/arrolio-python`; the TypeScript
  package in `arrolio/arrolio-ts`. The C ABI (`arrolio-ffi`) and the raw WASM
  bindings stay in this repository; the npm package (`arrolio`) combines them
  with the TypeScript wrapper in `arrolio/arrolio-ts`.
