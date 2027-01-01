# DesignCraft model attribution

The wave-2 frame/story document model (`arrolio::frame_document`) and its
composition modules are clean-room reimplementations informed by the
document-model layout of the DesignCraft project (`storytold/designcraft`,
licensed MIT OR Apache-2.0), specifically the headless `crates/doc` model,
`crates/compose` composition algorithms and the `crates/idml` mapping.

- No DesignCraft source code is copied verbatim; types, field names and
  validation rules are written for Arrolio's contract and tests.
- Editor/UI-only modules (undo, selection, edit commands, clipboard) and the
  bundled fonts/assets are out of scope.
- The upstream project remains the reference for behavioral parity cases;
  Arrolio's implementations live in this crate and are covered by its own
  test suite.
