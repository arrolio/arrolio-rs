//! Streaming layout protocol events (`FlowEvent`, `PageEvent`) and JSON Lines
//! framing.
//!
//! Every event on the wire is a canonical JSON object:
//! `{"protocol":1,"seq":N,"kind":"...","payload":{...}}`. See design
//! documentation `16-wave2-stream-frame-extensions.md` (§1).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::canonical::canonical_compact_json;
use crate::common::Rect;
use crate::content_model::Metadata;
use crate::error::{ModelError, Result};
use crate::psm::BoxItem;
use crate::stream::deferred::DeferredItem;
use crate::stream::store::PageArtifact;

/// Wire protocol major version emitted and accepted by this implementation.
pub const PROTOCOL_VERSION: u16 = 1;

/// Default maximum size of one JSON Lines event record (16 MiB).
pub const DEFAULT_MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Kind names for input (`FlowEvent`) records.
pub mod flow_kind {
    pub const DOCUMENT_START: &str = "flow.document_start";
    pub const STYLE_DEF: &str = "flow.style_def";
    pub const PARAGRAPH_START: &str = "flow.paragraph_start";
    pub const PARAGRAPH_END: &str = "flow.paragraph_end";
    pub const TEXT_RUN: &str = "flow.text_run";
    pub const INLINE_BREAK: &str = "flow.inline_break";
    pub const HEADING: &str = "flow.heading";
    pub const NOTE_REF: &str = "flow.note_ref";
    pub const MARKER: &str = "flow.marker";
    pub const ANCHOR: &str = "flow.anchor";
    pub const LINK: &str = "flow.link";
    pub const PAGE_BREAK: &str = "flow.page_break";
    pub const DOCUMENT_END: &str = "flow.document_end";

    /// Every recognized input event kind.
    pub const ALL: &[&str] = &[
        DOCUMENT_START,
        STYLE_DEF,
        PARAGRAPH_START,
        PARAGRAPH_END,
        TEXT_RUN,
        INLINE_BREAK,
        HEADING,
        NOTE_REF,
        MARKER,
        ANCHOR,
        LINK,
        PAGE_BREAK,
        DOCUMENT_END,
    ];

    /// Whether `kind` is a recognized input event kind.
    pub fn is_known(kind: &str) -> bool {
        ALL.contains(&kind)
    }
}

/// Kind names for output (`PageEvent`) records.
pub mod page_kind {
    pub const PAGE_START: &str = "page.start";
    pub const PAGE_BOX: &str = "page.box";
    pub const PAGE_DEFERRED: &str = "page.deferred";
    pub const PAGE_FOOTNOTE: &str = "page.footnote";
    pub const PAGE_END: &str = "page.end";
    pub const PAGE_DEFERRED_RESOLVED: &str = "page.deferred_resolved";
    pub const ARTIFACT_PAGE: &str = "artifact.page";
    pub const STREAM_END: &str = "stream.end";
}

/// A protocol event envelope. `FlowEvent` and `PageEvent` share the wire
/// shape and differ only in direction and payload kinds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    /// Protocol major version (`PROTOCOL_VERSION` for wave 2).
    pub protocol: u16,
    /// Zero-based, strictly increasing event sequence number.
    pub seq: u64,
    /// Namespaced event kind (`flow.*`, `page.*`, `artifact.*`, `stream.*`).
    pub kind: String,
    /// Kind-specific payload.
    pub payload: Value,
}

/// Input event type alias.
pub type FlowEvent = EventEnvelope;
/// Output event type alias.
pub type PageEvent = EventEnvelope;

impl EventEnvelope {
    /// Builds a v1 envelope from a typed payload.
    pub fn new(seq: u64, kind: impl Into<String>, payload: impl Serialize) -> Result<Self> {
        let payload = serde_json::to_value(payload)?;
        Ok(Self {
            protocol: PROTOCOL_VERSION,
            seq,
            kind: kind.into(),
            payload,
        })
    }

    /// Canonical JSON Lines record (compact sorted-key JSON + `\n`).
    pub fn to_canonical_line(&self) -> Result<String> {
        let mut line = canonical_compact_json(self)?;
        line.push('\n');
        Ok(line)
    }

    /// Parses one JSON object line into an envelope.
    pub fn from_json_line(line: &str) -> Result<Self> {
        serde_json::from_str(line)
            .map_err(|error| ModelError::Stream(format!("invalid event JSON: {error}")))
    }
}

// ---------------------------------------------------------------------------
// Input payloads
// ---------------------------------------------------------------------------

/// `flow.document_start`: document metadata (overlaid on the layout rules
/// metadata).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DocumentStartPayload {
    #[serde(default)]
    pub metadata: Metadata,
}

/// `flow.style_def`: named style override (`attrs` uses the flavor
/// `layout_spec.yml` style attribute names).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleDefPayload {
    pub name: String,
    #[serde(default)]
    pub attrs: BTreeMap<String, Value>,
}

/// `flow.paragraph_start`: starts a paragraph with a named style and optional
/// anchor id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ParagraphStartPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_id: Option<String>,
}

/// `flow.paragraph_end`: no payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ParagraphEndPayload {}

/// `flow.text_run`: styled run text; `style` names a character style
/// override, absent inherits the paragraph style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextRunPayload {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

/// `flow.inline_break`: `"line"` (default) or `"page"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InlineBreakPayload {
    #[serde(default = "default_inline_break")]
    pub kind: String,
}

fn default_inline_break() -> String {
    "line".to_string()
}

impl Default for InlineBreakPayload {
    fn default() -> Self {
        Self {
            kind: default_inline_break(),
        }
    }
}

/// `flow.heading`: block-level heading flowable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadingPayload {
    #[serde(default = "default_heading_level")]
    pub level: u32,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

fn default_heading_level() -> u32 {
    1
}

/// `flow.note_ref`: footnote reference and body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteRefPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub marker: String,
    pub body: String,
}

/// `flow.marker`: running-element marker (`position: running(name)`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkerPayload {
    pub name: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

/// `flow.anchor`: names a link target at the next block/paragraph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnchorPayload {
    pub id: String,
}

/// `flow.link`: deferred link from an optional source anchor to a target
/// anchor id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkPayload {
    pub id: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// `flow.page_break`: optional named page master for the following content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PageBreakPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
}

/// `flow.document_end`: no payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DocumentEndPayload {}

// ---------------------------------------------------------------------------
// Output payloads
// ---------------------------------------------------------------------------

/// `page.start`: page geometry and page master.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageStartPayload {
    pub page: u32,
    pub page_master: String,
    pub width: f64,
    pub height: f64,
}

/// `page.box`: one placed PSM box in a page region.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageBoxPayload {
    pub page: u32,
    pub region: String,
    pub item: BoxItem,
}

/// `page.footnote`: one resolved footnote annotation on its page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageFootnotePayload {
    pub page: u32,
    pub id: String,
    pub anchor: String,
    pub rect: Rect,
}

/// `page.deferred`: deferred items still pending when the page was emitted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageDeferredPayload {
    pub page: u32,
    pub pending: Vec<DeferredItem>,
}

/// `page.deferred_resolved`: deferred items resolved after the final page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeferredResolvedPayload {
    pub items: Vec<DeferredItem>,
}

/// `page.end`: page boundary with its artifact digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageEndPayload {
    pub page: u32,
    pub digest: String,
    pub width: f64,
    pub height: f64,
}

/// `artifact.page`: immutable page artifact handed to the sink.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactPagePayload {
    pub artifact: PageArtifact,
}

/// `stream.end`: finalization summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamEndPayload {
    pub pages: u32,
    pub diagnostics: usize,
    pub pdf_digest: String,
}

// ---------------------------------------------------------------------------
// JSON Lines decoder
// ---------------------------------------------------------------------------

/// Incremental JSON Lines event decoder. Input may be split at arbitrary byte
/// boundaries (including inside a UTF-8 code point): complete lines are
/// decoded only once their terminating newline arrives.
#[derive(Debug, Clone)]
pub struct EventDecoder {
    buffer: Vec<u8>,
    max_line_bytes: usize,
}

impl EventDecoder {
    /// Creates a decoder limited to `max_line_bytes` per event record.
    pub fn new(max_line_bytes: usize) -> Self {
        Self {
            buffer: Vec::new(),
            max_line_bytes,
        }
    }

    /// Decodes every complete line in `chunk`; returns the events in order.
    pub fn push_chunk(&mut self, chunk: &[u8]) -> Result<Vec<FlowEvent>> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
            if position > self.max_line_bytes {
                self.buffer.clear();
                return Err(ModelError::StreamLimit(format!(
                    "event line exceeds {} bytes",
                    self.max_line_bytes
                )));
            }
            let line: Vec<u8> = self.buffer[..position].to_vec();
            self.buffer.drain(..=position);
            if let Some(event) = parse_line(&line)? {
                events.push(event);
            }
        }
        if self.buffer.len() > self.max_line_bytes {
            self.buffer.clear();
            return Err(ModelError::StreamLimit(format!(
                "event line exceeds {} bytes",
                self.max_line_bytes
            )));
        }
        Ok(events)
    }

    /// Flushes a trailing non-empty line that did not end with a newline.
    pub fn finish(&mut self) -> Result<Vec<FlowEvent>> {
        if self.buffer.is_empty() {
            return Ok(Vec::new());
        }
        let line = std::mem::take(&mut self.buffer);
        Ok(parse_line(&line)?.into_iter().collect())
    }

    /// Whether the decoder holds an incomplete line.
    pub fn has_pending(&self) -> bool {
        !self.buffer.is_empty()
    }
}

fn parse_line(bytes: &[u8]) -> Result<Option<FlowEvent>> {
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    if start == end {
        return Ok(None);
    }
    let text = std::str::from_utf8(&bytes[start..end])
        .map_err(|error| ModelError::Stream(format!("event line is not UTF-8: {error}")))?;
    EventEnvelope::from_json_line(text).map(Some)
}
