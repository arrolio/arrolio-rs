//! Builds table-of-contents line flowables from recorded heading
//! entries. Mirrors Ruby `Arrolio::TocBuilder`.

use std::collections::BTreeMap;

use crate::flow_context::HeadingEntry;
use crate::flowables::{TextStyle, TocLineFlowable};

/// Style id for a heading level: levels `>= 2` use the `sub` rules key
/// (default `toc_entry_sub`), level 1 uses `entry` (default `toc_entry`).
pub fn style_id_for(level: u32, styles: &BTreeMap<String, String>) -> String {
    let (key, default_style) = if level >= 2 {
        ("sub", "toc_entry_sub")
    } else {
        ("entry", "toc_entry")
    };
    styles
        .get(key)
        .cloned()
        .unwrap_or_else(|| default_style.to_string())
}

/// Builds one [`TocLineFlowable`] per heading entry, in entry order.
///
/// The line label is `"{number} {title}"` when the entry is numbered,
/// otherwise the bare title. `styles` maps the `entry`/`sub` rules keys
/// to style ids; `resolve_style` turns the resulting style id (e.g.
/// `toc_entry`, `toc_entry_sub`) into a [`TextStyle`].
pub fn build_flowables<F>(
    entries: &[HeadingEntry],
    styles: &BTreeMap<String, String>,
    resolve_style: F,
) -> Vec<TocLineFlowable>
where
    F: Fn(&str) -> TextStyle,
{
    entries
        .iter()
        .map(|entry| {
            let label = match &entry.number {
                Some(number) => format!("{number} {}", entry.title),
                None => entry.title.clone(),
            };
            let style_id = style_id_for(entry.level, styles);
            TocLineFlowable::new(label, entry.page_number, resolve_style(&style_id))
                .with_level(entry.level)
        })
        .collect()
}
