//! Deferred layout state: anchors, links, table of contents, outlines, page
//! totals and footnotes resolved after the page flow is composed.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{ModelError, Result};
use crate::flow_context::HeadingEntry;

/// Kinds of deferred items tracked by [`DeferredState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeferredKind {
    Anchor,
    Link,
    Toc,
    PageTotal,
    Outline,
    Footnote,
}

impl DeferredKind {
    /// Stable snake_case name used in payloads and diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anchor => "anchor",
            Self::Link => "link",
            Self::Toc => "toc",
            Self::PageTotal => "page_total",
            Self::Outline => "outline",
            Self::Footnote => "footnote",
        }
    }
}

impl fmt::Display for DeferredKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Public snapshot of one deferred item (pending or resolved).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeferredItem {
    pub kind: DeferredKind,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<u32>,
    /// Whether the item is resolved by the time it is emitted.
    pub resolved: bool,
}

#[derive(Debug, Clone)]
struct DeferredEntry {
    kind: DeferredKind,
    id: String,
    target: Option<String>,
    source: Option<String>,
    source_page: Option<u32>,
    page: Option<u32>,
    value: Option<u32>,
    resolved: bool,
}

impl DeferredEntry {
    fn item(&self, resolved: bool) -> DeferredItem {
        DeferredItem {
            kind: self.kind,
            id: self.id.clone(),
            target: self.target.clone(),
            page: self.page,
            value: self.value,
            resolved,
        }
    }
}

/// Mutable deferred-resolution state owned by a [`crate::stream::StreamLayout`].
#[derive(Debug, Clone, Default)]
pub struct DeferredState {
    entries: Vec<DeferredEntry>,
}

impl DeferredState {
    /// Creates an empty deferred state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an anchor definition; duplicate ids are rejected.
    pub fn register_anchor(&mut self, id: impl Into<String>) -> Result<()> {
        let id = id.into();
        self.reject_duplicate(DeferredKind::Anchor, &id)?;
        self.entries.push(DeferredEntry {
            kind: DeferredKind::Anchor,
            id,
            target: None,
            source: None,
            source_page: None,
            page: None,
            value: None,
            resolved: false,
        });
        Ok(())
    }

    /// Registers a link to `target` with an optional source anchor id.
    pub fn register_link(
        &mut self,
        id: impl Into<String>,
        target: impl Into<String>,
        source: Option<String>,
    ) -> Result<()> {
        let id = id.into();
        self.reject_duplicate(DeferredKind::Link, &id)?;
        self.entries.push(DeferredEntry {
            kind: DeferredKind::Link,
            id,
            target: Some(target.into()),
            source,
            source_page: None,
            page: None,
            value: None,
            resolved: false,
        });
        Ok(())
    }

    /// Registers a footnote by id.
    pub fn register_footnote(&mut self, id: impl Into<String>) -> Result<()> {
        let id = id.into();
        self.reject_duplicate(DeferredKind::Footnote, &id)?;
        self.entries.push(DeferredEntry {
            kind: DeferredKind::Footnote,
            id,
            target: None,
            source: None,
            source_page: None,
            page: None,
            value: None,
            resolved: false,
        });
        Ok(())
    }

    /// Adds a page-total item resolved by [`Self::resolve_page_totals`].
    pub fn register_page_total(&mut self, id: impl Into<String>) {
        self.entries.push(DeferredEntry {
            kind: DeferredKind::PageTotal,
            id: id.into(),
            target: None,
            source: None,
            source_page: None,
            page: None,
            value: None,
            resolved: false,
        });
    }

    /// Derives table-of-contents and outline entries from recorded headings.
    pub fn add_headings(&mut self, headings: &[HeadingEntry]) {
        for (index, heading) in headings.iter().enumerate() {
            let id = heading
                .id
                .clone()
                .unwrap_or_else(|| format!("heading-{}", index + 1));
            for kind in [DeferredKind::Toc, DeferredKind::Outline] {
                self.entries.push(DeferredEntry {
                    kind,
                    id: id.clone(),
                    target: heading.id.clone(),
                    source: None,
                    source_page: None,
                    page: Some(heading.page_number),
                    value: None,
                    resolved: true,
                });
            }
        }
    }

    /// Resolves anchor definitions against the page map built from PSM
    /// anchors. Every registered anchor must resolve.
    pub fn resolve_anchors(&mut self, pages: &BTreeMap<String, u32>) -> Result<()> {
        for entry in &mut self.entries {
            if entry.kind != DeferredKind::Anchor {
                continue;
            }
            let Some(page) = pages.get(&entry.id).copied() else {
                return Err(ModelError::Stream(format!(
                    "unresolved anchor `{}`",
                    entry.id
                )));
            };
            entry.page = Some(page);
            entry.resolved = true;
        }
        Ok(())
    }

    /// Resolves links against the anchor page map; every link target (and
    /// optional source anchor) must resolve.
    pub fn resolve_links(&mut self, anchor_pages: &BTreeMap<String, u32>) -> Result<()> {
        for entry in &mut self.entries {
            if entry.kind != DeferredKind::Link {
                continue;
            }
            let Some(target) = entry.target.as_ref() else {
                return Err(ModelError::Stream(format!(
                    "link `{}` has no target",
                    entry.id
                )));
            };
            let Some(page) = anchor_pages.get(target).copied() else {
                return Err(ModelError::Stream(format!(
                    "unresolved link target `{target}` for link `{}`",
                    entry.id
                )));
            };
            let source_page = match entry.source.as_ref() {
                Some(source) => {
                    let Some(source_page) = anchor_pages.get(source).copied() else {
                        return Err(ModelError::Stream(format!(
                            "unresolved link source anchor `{source}` for link `{}`",
                            entry.id
                        )));
                    };
                    Some(source_page)
                }
                None => None,
            };
            entry.page = Some(page);
            entry.source_page = source_page;
            entry.resolved = true;
        }
        Ok(())
    }

    /// Resolves footnotes against the footnote-id → page map.
    pub fn resolve_footnotes(&mut self, pages: &BTreeMap<String, u32>) -> Result<()> {
        for entry in &mut self.entries {
            if entry.kind != DeferredKind::Footnote {
                continue;
            }
            let Some(page) = pages.get(&entry.id).copied() else {
                return Err(ModelError::Stream(format!(
                    "unresolved footnote `{}`",
                    entry.id
                )));
            };
            entry.page = Some(page);
            entry.resolved = true;
        }
        Ok(())
    }

    /// Resolves page totals to the final page count.
    pub fn resolve_page_totals(&mut self, page_count: u32) {
        for entry in &mut self.entries {
            if entry.kind == DeferredKind::PageTotal {
                entry.value = Some(page_count);
                entry.resolved = true;
            }
        }
    }

    /// Fails if any deferred item is still unresolved.
    pub fn ensure_resolved(&self) -> Result<()> {
        for entry in &self.entries {
            if !entry.resolved {
                return Err(ModelError::Stream(format!(
                    "unresolved deferred {} `{}`",
                    entry.kind, entry.id
                )));
            }
        }
        Ok(())
    }

    /// Number of registered deferred items.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no deferred item is registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// All deferred items in registration order.
    pub fn items(&self) -> Vec<DeferredItem> {
        self.entries
            .iter()
            .map(|entry| entry.item(entry.resolved))
            .collect()
    }

    /// Resolved deferred items only.
    pub fn resolved_items(&self) -> Vec<DeferredItem> {
        self.entries
            .iter()
            .filter(|entry| entry.resolved)
            .map(|entry| entry.item(true))
            .collect()
    }

    /// Items still pending when `page` is emitted: forward references whose
    /// resolved target page is later than `page`, links whose source lies on
    /// or before `page` and whose target lies after it, and page totals
    /// whose value is only known after the final page.
    pub fn pending_on_page(&self, page: u32) -> Vec<DeferredItem> {
        let mut pending = Vec::new();
        for entry in &self.entries {
            let is_pending = match entry.kind {
                DeferredKind::PageTotal => true,
                DeferredKind::Link => match (entry.source_page, entry.page) {
                    (Some(source), Some(target)) => page >= source && page < target,
                    (None, Some(target)) => page < target,
                    _ => true,
                },
                _ => match entry.page {
                    Some(target) => target > page,
                    None => true,
                },
            };
            if is_pending {
                pending.push(entry.item(false));
            }
        }
        pending
    }

    fn reject_duplicate(&self, kind: DeferredKind, id: &str) -> Result<()> {
        if self
            .entries
            .iter()
            .any(|entry| entry.kind == kind && entry.id == id)
        {
            return Err(ModelError::Stream(format!(
                "duplicate deferred {} id `{id}`",
                kind.as_str()
            )));
        }
        Ok(())
    }
}
