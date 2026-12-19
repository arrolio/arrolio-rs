# Changelog

All notable changes to `arrolio` will be documented in this file.

## [Unreleased]

### Added — 2026-12-19 (PSM and PPS languages)

- `arrolio::language` — textual PSM and PPS languages with a published
  EBNF (see `docs/language.md`): recursive-descent parser, canonical
  deterministic printer, geometry constructors (`rect`, `point`, `size`,
  `grid`, `range`, path commands `M/L/C/Q/Z`), comments, typed
  `ModelError::Language { line, column, message }` diagnostics.
- Lossless round-trip `parse(print(model)) == model` for both models,
  covering every box/run kind and every PPS op; fixtures and
  `tests/language.rs`.

### Added — 2026-12-19 (workspace + models v0)

- Single `arrolio` crate with the model contract: Content, LayoutSpec, PSM,
  PPS, diagnostics, registries, canonical JSON.
- Schema envelope (`schema`, `schema_version` 0.1.0) on every document.
- 20 built-in CHAM annotation kinds and the shared diagnostic code registry
  embedded in the crate.
- LayoutSpec rule selector parser/printer (content role / node type +
  page pseudo-classes).
- Vendored `schemas/` (JSON Schema 2020-12 + fixtures) from
  `arrolio/arrolio`; tests validate all fixtures and round-trip them through
  the Rust types.
- CI workflow modeled on the parsanol Rust pipeline (lint, security, tests
  on six platforms, MSRV, docs, publish check).
