//! Wave-2 streaming layout protocol: `FlowEvent` → `StreamLayout` →
//! `PageEvent` → `PdfSink`.
//!
//! The wire contract is specified in design documentation
//! `16-wave2-stream-frame-extensions.md` (§1). Input events arrive either
//! typed ([`FlowEvent`]) or as chunked canonical JSON Lines bytes
//! ([`StreamLayout::push_bytes`]); output is a deterministic sequence of
//! [`PageEvent`] records plus spooled [`PageArtifact`] pages finalized into
//! PDF bytes by a [`PdfSink`].
//!
//! ```
//! use std::sync::Arc;
//! use arrolio::layout_spec::{LayoutSpec, Loader};
//! use arrolio::stream::{
//!     DocumentEndPayload, DocumentStartPayload, FlowEvent, LayoutRules, ParagraphEndPayload,
//!     ParagraphStartPayload, StreamLayout, TextRunPayload, flow_kind,
//! };
//! # fn demo() -> arrolio::Result<()> {
//! let yaml = "default_page_template: body\npage_templates:\n  body:\n    page_size: A4\n    margins: { top: 50, bottom: 50, left: 50, right: 50 }\nstyles:\n  body: { font_name: Times-Roman, font_size: 11 }\n";
//! let spec = Loader::load(yaml)?;
//! let rules = Arc::new(LayoutRules::from_spec(spec));
//! let mut layout = StreamLayout::new(rules);
//! layout.push(FlowEvent::new(0, flow_kind::DOCUMENT_START, DocumentStartPayload::default())?)?;
//! layout.push(FlowEvent::new(1, flow_kind::PARAGRAPH_START, ParagraphStartPayload { style: Some("body".into()), anchor_id: Some("intro".into()) })?)?;
//! layout.push(FlowEvent::new(2, flow_kind::TEXT_RUN, TextRunPayload { text: "Hello stream".into(), style: None })?)?;
//! layout.push(FlowEvent::new(3, flow_kind::PARAGRAPH_END, ParagraphEndPayload {})?)?;
//! let events = layout.push(FlowEvent::new(4, flow_kind::DOCUMENT_END, DocumentEndPayload {})?)?;
//! let output = layout.finish()?;
//! assert!(!output.pdf.is_empty());
//! # Ok(())
//! # }
//! ```

pub mod deferred;
pub mod events;
pub mod layout;
pub mod sink;
pub mod store;

pub use deferred::{DeferredItem, DeferredKind, DeferredState};
pub use events::{
    flow_kind, page_kind, AnchorPayload, ArtifactPagePayload, DeferredResolvedPayload,
    DocumentEndPayload, DocumentStartPayload, EventDecoder, EventEnvelope, FlowEvent,
    HeadingPayload, InlineBreakPayload, LinkPayload, MarkerPayload, NoteRefPayload, PageBoxPayload,
    PageBreakPayload, PageDeferredPayload, PageEndPayload, PageEvent, PageFootnotePayload,
    PageStartPayload, ParagraphEndPayload, ParagraphStartPayload, StreamEndPayload,
    StyleDefPayload, TextRunPayload, DEFAULT_MAX_LINE_BYTES, PROTOCOL_VERSION,
};
pub use layout::{
    LayoutRules, StreamLayout, StreamOutput, StreamState, DEFAULT_MAX_DEFERRED, DEFAULT_MAX_EVENTS,
    DEFAULT_MAX_FLOWABLES,
};
pub use sink::{EikogramPdfSink, PdfSink, StreamDocumentMeta};
pub use store::{PageArtifact, PageStore, MAX_SPOOL_PAGES};
