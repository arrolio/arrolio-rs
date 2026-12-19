//! Configurable text hierarchy application (design 01 §Text hierarchy,
//! 02 `HierarchySchema`, 14 §Configurable text hierarchy; design issue #32).
//!
//! A [`HierarchySchema`] is an ordered list of [`HierarchyLevel`]s. Applying
//! it to a section tree fills in each section's position fields from its
//! nesting `level` and sibling index:
//!
//! * `level_name` — the schema level's `name`;
//! * `index` — the 1-based position among siblings at that level;
//! * `label` — `prefix` + formatted number + `suffix`, where the number is
//!   the dotted hierarchical path (`2.1.3`) formatted according to the
//!   level's `numbering`.
//!
//! The schema is data: no level names are hard-coded here. CHAM's
//! 部·卷·篇·章, a journal's volume·issue·section·article and a book's
//! part·chapter·section are all instances of the same structure.
//!
//! Two entry points cover the two section trees in the crate: the schema
//! [`Content`] model ([`apply_to_content`]) and the runtime content model
//! ([`apply_to_document`]) used by the flow builder. Renderers read `toc`
//! from the active schema through [`effective_hierarchy`] and
//! [`toc_included`].

use std::collections::BTreeMap;

use serde_json::Value;

use crate::common::{HierarchyLevel, HierarchySchema, Numbering};
use crate::content::{Block, Content, Section};
use crate::content_model::{Document, Node, Section as RuntimeSection};

/// Returns the schema that governs `content`: the document's own `hierarchy`,
/// falling back to the publication's series-level hierarchy.
pub fn effective_hierarchy(content: &Content) -> Option<&HierarchySchema> {
    content.hierarchy.as_ref().or_else(|| {
        content
            .publication
            .as_ref()
            .and_then(|publication| publication.hierarchy.as_ref())
    })
}

/// Returns the schema entry for a 1-based section `level`.
pub fn level_for(schema: &HierarchySchema, level: u32) -> Option<&HierarchyLevel> {
    let index = usize::try_from(level.checked_sub(1)?).ok()?;
    schema.levels.get(index)
}

/// Whether sections at `level` (1-based) appear in generated tables of
/// contents. Levels outside the schema default to included.
pub fn toc_included(schema: &HierarchySchema, level: u32) -> bool {
    level_for(schema, level)
        .and_then(|level| level.toc)
        .unwrap_or(true)
}

/// Formats a section label for `level` from its 1-based path `components`.
///
/// `components` runs from the outermost numbered ancestor to the section
/// itself (`[2, 1, 3]` renders `"2.1.3"`). Supported numbering values are
/// hierarchical decimal (the default), `decimal`, `chinese`/`cjk`,
/// `roman`/`upper-roman`/`lower-roman`, `alpha`/`alphabetic`/
/// `lower-alpha`/`upper-alpha`, and `none` (no label). A structured
/// numbering object may carry `style` and `sep` (also `separator`).
///
/// `prefix` and `suffix` wrap the formatted number and both default to the
/// empty string; `None` is returned when numbering is disabled or the
/// formatted label is empty.
pub fn format_label(level: &HierarchyLevel, components: &[u32]) -> Option<String> {
    let (style, separator) = numbering_style(level);
    let normalized = style.trim().to_ascii_lowercase();
    if matches!(normalized.as_str(), "none" | "no" | "nil" | "off" | "false") {
        return None;
    }
    let formatted = components
        .iter()
        .map(|component| format_component(&normalized, *component))
        .collect::<Vec<_>>()
        .join(&separator);
    let prefix = level.prefix.as_deref().unwrap_or("");
    let suffix = level.suffix.as_deref().unwrap_or("");
    let label = format!("{prefix}{formatted}{suffix}");
    if label.is_empty() {
        None
    } else {
        Some(label)
    }
}

fn numbering_style(level: &HierarchyLevel) -> (String, String) {
    match &level.numbering {
        None => ("hierarchical".to_string(), ".".to_string()),
        Some(Numbering::Text(text)) => (text.clone(), ".".to_string()),
        Some(Numbering::Structured(map)) => {
            let style = map
                .get("style")
                .and_then(Value::as_str)
                .unwrap_or("hierarchical")
                .to_string();
            let separator = map
                .get("sep")
                .or_else(|| map.get("separator"))
                .and_then(Value::as_str)
                .unwrap_or(".")
                .to_string();
            (style, separator)
        }
    }
}

fn format_component(style: &str, value: u32) -> String {
    match style {
        "chinese" | "cjk" | "chinese-numeral" | "chinese-numerals" => {
            crate::numerals::chinese_numeral(value)
        }
        "lower-roman" => roman_numeral(value).to_ascii_lowercase(),
        "roman" | "upper-roman" => roman_numeral(value),
        "alpha" | "alphabetic" | "lower-alpha" => alpha_numeral(value, false),
        "upper-alpha" | "upper-alphabetic" => alpha_numeral(value, true),
        _ => value.to_string(),
    }
}

fn roman_numeral(value: u32) -> String {
    if value == 0 || value > 3999 {
        return value.to_string();
    }
    const TABLE: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut remaining = value;
    let mut out = String::new();
    for (amount, symbol) in TABLE {
        while remaining >= amount {
            out.push_str(symbol);
            remaining -= amount;
        }
    }
    out
}

fn alpha_numeral(value: u32, uppercase: bool) -> String {
    if value == 0 {
        return "0".to_string();
    }
    let mut remaining = value;
    let mut letters = Vec::new();
    while remaining > 0 {
        let offset = (remaining - 1) % 26;
        let letter = char::from(b'a' + u8::try_from(offset).unwrap_or(0));
        letters.push(letter);
        remaining = (remaining - 1) / 26;
    }
    letters.reverse();
    let text: String = letters.into_iter().collect();
    if uppercase {
        text.to_ascii_uppercase()
    } else {
        text
    }
}

fn path_components(ancestors: &[(u32, u32)], level: u32, index: u32) -> Vec<u32> {
    let mut components: Vec<u32> = ancestors
        .iter()
        .filter(|(ancestor_level, _)| *ancestor_level < level)
        .map(|(_, ancestor_index)| *ancestor_index)
        .collect();
    components.push(index);
    components
}

fn next_index(counters: &mut BTreeMap<u32, u32>, level: u32) -> u32 {
    let counter = counters.entry(level).or_insert(0);
    *counter += 1;
    *counter
}

impl Content {
    /// Applies `schema` to this document's section tree (see
    /// [`apply_to_content`]).
    pub fn apply_hierarchy(&mut self, schema: &HierarchySchema) {
        apply_to_content(self, schema);
    }
}

/// Applies the hierarchy embedded in `content` (`content.hierarchy`, or the
/// publication hierarchy when the document has none). Returns whether a
/// schema was applied.
pub fn apply_content_hierarchy(content: &mut Content) -> bool {
    let Some(schema) = effective_hierarchy(content).cloned() else {
        return false;
    };
    apply_to_content(content, &schema);
    true
}

/// Applies `schema` to `content`'s section tree and records the schema in
/// `content.hierarchy` so renderers honour its `toc` settings.
pub fn apply_to_content(content: &mut Content, schema: &HierarchySchema) {
    apply_to_blocks(&mut content.body, schema);
    if let Some(publication) = &mut content.publication {
        if let Some(volumes) = &mut publication.volumes {
            for volume in volumes {
                if let Some(issues) = &mut volume.issues {
                    for issue in issues {
                        if let Some(sections) = &mut issue.sections {
                            for section in sections {
                                if let Some(articles) = &mut section.articles {
                                    for article in articles {
                                        if let Some(body) = &mut article.body {
                                            apply_to_blocks(body, schema);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    content.hierarchy = Some(schema.clone());
}

/// Applies `schema` to a block tree, recursively filling in every
/// `Block::Section`'s `level_name`, `index` and `label`.
pub fn apply_to_blocks(blocks: &mut [Block], schema: &HierarchySchema) {
    apply_block_list(blocks, schema, &[]);
}

fn apply_block_list(blocks: &mut [Block], schema: &HierarchySchema, ancestors: &[(u32, u32)]) {
    let mut counters: BTreeMap<u32, u32> = BTreeMap::new();
    for block in blocks {
        match block {
            Block::Section(section) => {
                apply_section(section, schema, ancestors, &mut counters);
            }
            Block::Part(part) => {
                if let Some(blocks) = &mut part.blocks {
                    apply_block_list(blocks, schema, ancestors);
                }
            }
            Block::Note(note) => apply_block_list(&mut note.blocks, schema, ancestors),
            Block::Example(example) => apply_block_list(&mut example.blocks, schema, ancestors),
            Block::Definition(definition) => {
                apply_block_list(&mut definition.blocks, schema, ancestors)
            }
            Block::Stanza(stanza) => apply_block_list(&mut stanza.blocks, schema, ancestors),
            Block::List(list) => {
                for item in &mut list.items {
                    if let Some(blocks) = &mut item.blocks {
                        apply_block_list(blocks, schema, ancestors);
                    }
                }
            }
            Block::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        if let Some(blocks) = &mut cell.blocks {
                            apply_block_list(blocks, schema, ancestors);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn apply_section(
    section: &mut Section,
    schema: &HierarchySchema,
    ancestors: &[(u32, u32)],
    counters: &mut BTreeMap<u32, u32>,
) {
    let level = section.level.max(1);
    let index = next_index(counters, level);
    section.index = Some(index);
    if let Some(level_def) = level_for(schema, level) {
        section.level_name = Some(level_def.name.clone());
        section.label = format_label(level_def, &path_components(ancestors, level, index));
    }
    let mut path = ancestors.to_vec();
    path.push((level, index));
    apply_block_list(&mut section.blocks, schema, &path);
}

/// Applies `schema` to a runtime [`Document`]'s body section tree, setting
/// each section's `number` to the schema-derived label so the flow builder
/// emits schema-numbered headings.
///
/// `preface` and `bibliography` sections are front/back matter and stay
/// unnumbered. Sections beyond the schema's depth keep their existing
/// numbering.
pub fn apply_to_document(document: &mut Document, schema: &HierarchySchema) {
    apply_runtime_sections(&mut document.sections, schema, &[]);
}

fn apply_runtime_sections(
    sections: &mut [RuntimeSection],
    schema: &HierarchySchema,
    ancestors: &[(u32, u32)],
) {
    let mut counters: BTreeMap<u32, u32> = BTreeMap::new();
    for section in sections {
        apply_runtime_section(section, schema, ancestors, &mut counters);
    }
}

fn apply_runtime_section(
    section: &mut RuntimeSection,
    schema: &HierarchySchema,
    ancestors: &[(u32, u32)],
    counters: &mut BTreeMap<u32, u32>,
) {
    let level = section.level.max(1);
    let index = next_index(counters, level);
    if let Some(level_def) = level_for(schema, level) {
        section.number = format_label(level_def, &path_components(ancestors, level, index));
    }
    let mut path = ancestors.to_vec();
    path.push((level, index));
    apply_runtime_nodes(&mut section.children, schema, &path);
}

fn apply_runtime_nodes(nodes: &mut [Node], schema: &HierarchySchema, ancestors: &[(u32, u32)]) {
    let mut counters: BTreeMap<u32, u32> = BTreeMap::new();
    for node in nodes {
        match node {
            Node::Section(section) => {
                apply_runtime_section(section, schema, ancestors, &mut counters);
            }
            Node::Heading(heading) => {
                let level = heading.level.max(1);
                let index = next_index(&mut counters, level);
                if let Some(level_def) = level_for(schema, level) {
                    heading.number =
                        format_label(level_def, &path_components(ancestors, level, index));
                }
            }
            Node::Note(note) => apply_runtime_nodes(&mut note.body, schema, ancestors),
            Node::Example(example) => apply_runtime_nodes(&mut example.body, schema, ancestors),
            Node::Footnote(footnote) => apply_runtime_nodes(&mut footnote.body, schema, ancestors),
            Node::TermEntry(entry) => apply_runtime_nodes(&mut entry.definition, schema, ancestors),
            Node::List(list) => {
                for item in &mut list.items {
                    apply_runtime_nodes(&mut item.content, schema, ancestors);
                }
            }
            Node::Table(table) => {
                for row in table.header.iter_mut().chain(table.body.iter_mut()) {
                    for cell in &mut row.cells {
                        apply_runtime_nodes(&mut cell.content, schema, ancestors);
                    }
                }
            }
            _ => {}
        }
    }
}
