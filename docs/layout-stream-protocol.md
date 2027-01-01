# `arrolio.layout_stream` v1 protocol

Streaming layout over a versioned JSON Lines event protocol, exposed
identically across Rust, C ABI, Ruby, Python and TypeScript/WASM. The
normative contract is design `16-wave2-stream-frame-extensions.md` §1; this
document summarizes the binding-visible session surface and golden corpus.

## Wire protocol

- Envelope: `{"protocol":1,"seq":N,"kind":"...","payload":{...}}` serialized
  as canonical compact JSON (sorted keys) terminated by `\n`.
- Input kinds (`FlowEvent`): `flow.document_start`, `flow.style_def`,
  `flow.paragraph_start`, `flow.paragraph_end`, `flow.text_run`,
  `flow.inline_break`, `flow.heading`, `flow.note_ref`, `flow.marker`,
  `flow.anchor`, `flow.link`, `flow.page_break`, `flow.document_end`.
- Output kinds (`PageEvent`): `page.start`, `page.box`, `page.deferred`,
  `page.footnote`, `page.end`, `artifact.page`, `page.deferred_resolved`,
  `stream.end`.
- Events must arrive with contiguous `seq` starting at 0; the first event must
  be `flow.document_start` and the last `flow.document_end`.
- Binding transport is UTF-8 text chunks (JSON Lines); chunk boundaries may
  split anywhere between characters/bytes inside a line; output events are
  emitted in deterministic order once complete.

## Session lifecycle

| Operation | Behaviour |
|---|---|
| open (`LayoutStreamSession::new` / `arrolio_stream_new` / wasm `LayoutStreamSession`) | Loads flavor + options once; state `Ready`. |
| feed | Accepts a chunk; returns newly emitted canonical PageEvent lines. Invalid protocol/state returns a typed error and moves the session to `Failed`; further feeds fail. |
| finish | Flushes a trailing unterminated line, lays out the document, resolves deferred state and finalizes the PDF; returns remaining PageEvent lines ending with `stream.end`. Idempotent (second call returns empty). |
| pdf | Returns finalized PDF bytes only after `finish` succeeded; before finish it returns a typed error. |
| free/cancel | Dropping/freeing the session releases all state; no global state is retained. |

Errors are typed: `ModelError::Stream` (protocol/state/unresolved deferred
items) and `ModelError::StreamLimit` (event, flowable, deferred, line and
page-store limits); bindings surface the typed message.

## Binding entry points

- Rust: `arrolio::stream::{StreamLayout, LayoutRules, PageStore, PdfSink}` and
  `arrolio::ffi::{LayoutStreamSession, layout_stream_events,
  layout_stream_pdf}`.
- C ABI (`include/arrolio.h`): `arrolio_layout_stream_events`,
  `arrolio_layout_stream_pdf`, and opaque session functions
  `arrolio_stream_new`, `arrolio_stream_feed`, `arrolio_stream_finish`,
  `arrolio_stream_pdf`, `arrolio_stream_free`.
- WASM: `layout_stream_events`, `layout_stream_pdf`, and the
  `LayoutStreamSession` class (`new`, `feed`, `finish`, `pdf`,
  `is_finished`).
- Ruby (`Arrolio::Native`): `_layout_stream_events`, `_layout_stream_pdf`.
  Python and TypeScript wrappers call the same C ABI / WASM operations.

## Page spools

`PageStore` supports `memory` (typed artifacts), `wasm` (canonical JSON byte
spool for no-filesystem builds) and `file` (one canonical JSON file per page
in a private temp directory owned and cleaned up by the store). WASM uses the
byte spool; native hosts may choose the file spool for bounded memory during
finalization.

## Golden corpus

`crates/arrolio/tests/fixtures/stream/` contains the `arrolio.layout_stream`
v1 flavor, input `events.jsonl`, golden `golden/page_events.jsonl` and
`golden/manifest.json` (input/page-event/PDF SHA-256, page artifacts, pages,
deferred count). `tests/stream_protocol_goldens.rs` verifies byte-identical
PageEvent lines and PDF across input chunk sizes (including UTF-8 splits),
C ABI one-shot functions and incremental sessions. The same fixture and
manifest are shared with the Ruby, Python and TypeScript binding suites.
