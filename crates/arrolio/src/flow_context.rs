//! State threaded through the layout pass: current page number, total
//! page count, the citation registry and recorded heading entries.
//! Mirrors Ruby `Arrolio::FlowContext` (without the LayoutSpec field).

use std::collections::BTreeMap;

use crate::common::Alignment;

/// A heading recorded during layout, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadingEntry {
    pub number: Option<String>,
    pub title: String,
    pub level: u32,
    pub page_number: u32,
    pub id: Option<String>,
}

impl HeadingEntry {
    pub fn new(title: impl Into<String>, level: u32, page_number: u32) -> Self {
        Self {
            number: None,
            title: title.into(),
            level,
            page_number,
            id: None,
        }
    }

    pub fn with_number(mut self, number: impl Into<String>) -> Self {
        self.number = Some(number.into());
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// A CSS running element (`position: running(<name>)`) value for one name
/// on one page: assignments are recorded in document order as the engine
/// lays out the flow, and `content: element(<name> [, policy])` margin
/// boxes select the first/last registered value on or before the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunningElementValue {
    /// First assignment on this page, or the value carried in from the
    /// previous page when the name is not assigned here.
    pub first: String,
    /// Last assignment on or before this page.
    pub last: String,
    /// Value in effect at the start of the page (the last assignment on
    /// an earlier page; empty when there is none).
    pub start: String,
    /// True when the name was assigned on this page.
    pub assigned_on_page: bool,
}

/// Per-page page furniture computed at finalize time: the active page
/// sequence role, formatted header/footer text, resolved alignments and
/// the page title template. Mirrors the header/footer/title fields of
/// Ruby `Output::Page`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageFurniture {
    pub number: u32,
    pub role: String,
    pub header_text: Option<String>,
    pub footer_text: Option<String>,
    pub header_align: Alignment,
    pub footer_align: Alignment,
    pub title_text: Option<String>,
    /// Active `generated.string_set` values on this page (`name -> value`).
    pub strings: BTreeMap<String, String>,
    /// Resolved `generated.counters` values on this page (`name ->
    /// formatted value`).
    pub counters: BTreeMap<String, String>,
    /// Active CSS running element values on this page
    /// (`name -> value`), from `position: running(<name>)` flowables.
    pub running_elements: BTreeMap<String, RunningElementValue>,
}

/// Layout-pass state: page number/count, first-seen citation pages,
/// the recorded heading entries (used to build the ToC), the per-page
/// furniture of the completed layout pass, and the resolved target page
/// numbers (content/heading/footnote ids and named generated targets).
#[derive(Debug, Clone, PartialEq)]
pub struct FlowContext {
    pub page_number: u32,
    pub page_count: Option<u32>,
    pub citations: BTreeMap<String, u32>,
    pub heading_entries: Vec<HeadingEntry>,
    pub pages: Vec<PageFurniture>,
    /// Resolved page numbers for targets: content/heading anchor ids,
    /// footnote ids, and named `generated.targets` entries.
    pub target_pages: BTreeMap<String, u32>,
}

impl Default for FlowContext {
    fn default() -> Self {
        Self {
            page_number: 1,
            page_count: None,
            citations: BTreeMap::new(),
            heading_entries: Vec::new(),
            pages: Vec::new(),
            target_pages: BTreeMap::new(),
        }
    }
}

impl FlowContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a heading in document order.
    pub fn record_heading(&mut self, entry: HeadingEntry) {
        self.heading_entries.push(entry);
    }

    /// Records the page of the first citation of `ref_id`; later
    /// citations keep the first recorded page.
    pub fn record_citation(&mut self, ref_id: impl Into<String>, page_number: u32) {
        self.citations.entry(ref_id.into()).or_insert(page_number);
    }

    /// Page number recorded for `ref_id`, if any.
    pub fn citation_for(&self, ref_id: &str) -> Option<u32> {
        self.citations.get(ref_id).copied()
    }

    /// Total page count once layout has completed.
    pub fn total_pages(&self) -> Option<u32> {
        self.page_count
    }

    /// Resolved page number for `target_id` (content anchor, heading id,
    /// footnote id, or named generated target), if any.
    pub fn target_page(&self, target_id: &str) -> Option<u32> {
        self.target_pages.get(target_id).copied()
    }

    /// Records the resolved page of `target_id`; later records keep the
    /// first recorded page.
    pub fn record_target(&mut self, target_id: impl Into<String>, page_number: u32) {
        self.target_pages
            .entry(target_id.into())
            .or_insert(page_number);
    }
}
