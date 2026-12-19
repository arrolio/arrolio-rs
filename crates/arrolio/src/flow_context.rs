//! State threaded through the layout pass: current page number, total
//! page count, the citation registry and recorded heading entries.
//! Mirrors Ruby `Arrolio::FlowContext` (without the LayoutSpec field).

use std::collections::BTreeMap;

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

/// Layout-pass state: page number/count, first-seen citation pages and
/// the recorded heading entries (used to build the ToC).
#[derive(Debug, Clone, PartialEq)]
pub struct FlowContext {
    pub page_number: u32,
    pub page_count: Option<u32>,
    pub citations: BTreeMap<String, u32>,
    pub heading_entries: Vec<HeadingEntry>,
}

impl Default for FlowContext {
    fn default() -> Self {
        Self {
            page_number: 1,
            page_count: None,
            citations: BTreeMap::new(),
            heading_entries: Vec::new(),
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
}
