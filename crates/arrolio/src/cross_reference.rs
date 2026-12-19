//! Heading → page-number registry collected during layout and queried
//! after layout (ToC, page citations, internal links). Mirrors Ruby
//! `Arrolio::Engine::CrossReferenceRegistry`.

use std::collections::BTreeMap;

/// One recorded heading reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: Option<String>,
    pub number: Option<String>,
    pub title: String,
    pub level: u32,
    pub page_number: u32,
}

/// Records headings in document order and resolves targets by id.
#[derive(Debug, Clone, Default)]
pub struct CrossReferenceRegistry {
    entries: Vec<Entry>,
    by_id: BTreeMap<String, usize>,
}

impl CrossReferenceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// All entries in document order (the order they were recorded).
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Records a heading during layout.
    pub fn record(&mut self, entry: Entry) -> &Entry {
        if let Some(id) = &entry.id {
            self.by_id.insert(id.clone(), self.entries.len());
        }
        self.entries.push(entry);
        self.entries.last().expect("entry was just pushed")
    }

    /// Page number for `target_id`, or `None` when it was not recorded.
    pub fn page_number_for(&self, target_id: &str) -> Option<u32> {
        self.by_id
            .get(target_id)
            .map(|&index| self.entries[index].page_number)
    }

    /// Full entry for `target_id`, or `None` when it was not recorded.
    pub fn entry_for(&self, target_id: &str) -> Option<&Entry> {
        self.by_id.get(target_id).map(|&index| &self.entries[index])
    }

    /// All entries in document order, optionally filtered to
    /// `level <= max_level`.
    pub fn toc_entries(&self, max_level: Option<u32>) -> Vec<&Entry> {
        match max_level {
            None => self.entries.iter().collect(),
            Some(max_level) => self
                .entries
                .iter()
                .filter(|entry| entry.level <= max_level)
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}
