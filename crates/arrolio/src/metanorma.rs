//! Metanorma presentation XML -> flowables adapter (first Rust slice,
//! mirroring Ruby `Arrolio::GenericAdapter` + `Arrolio::GenericFlowBuilder`).
//!
//! Walks the block structure of a presentation document — the document
//! title, clauses/sections/parts/annexes, paragraphs and lists — and emits
//! `TextFlowable`s in document order. Heading styles are derived from the
//! supplied base `TextStyle`; inline markup is flattened into paragraph
//! text with collapsed whitespace. Unrecognized wrappers are traversed so
//! their content is not dropped. The shared diagnostic registry has no
//! Metanorma-specific codes, so unknown wrappers do not emit diagnostics.

use crate::diagnostics::Diagnostic;
use crate::error::ModelError;
use crate::flowables::{TextFlowable, TextStyle};
use crate::textlayout::ParagraphRun;
use crate::xml::{self, Element, Node};

/// Result of adapting a Metanorma presentation document.
#[derive(Debug, Clone)]
pub struct MetanormaBuild {
    pub flowables: Vec<TextFlowable>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Adapts a Metanorma presentation XML document to text flowables.
pub fn to_flowables(xml: &str, base_style: &TextStyle) -> Result<MetanormaBuild, ModelError> {
    let root = xml::parse(xml)?;
    let mut builder = Builder::new(base_style);
    builder.walk_root(&root);
    Ok(builder.finish())
}

const HEADING_FONT: &str = "Times-Bold";
/// Document title size multiplier: 12pt base -> 18pt title.
const TITLE_SIZE_FACTOR: f64 = 1.5;
/// Level-1 heading size added to the base: 12pt base -> 14pt.
const HEADING_LEVEL1_DELTA: f64 = 2.0;
/// Each nested heading level shrinks by this many points.
const HEADING_LEVEL_STEP: f64 = 1.5;
const MIN_HEADING_SIZE: f64 = 8.0;
const TITLE_MARGIN_TOP: f64 = 12.0;
const TITLE_MARGIN_BOTTOM: f64 = 8.0;
const HEADING_MARGIN_TOP: f64 = 10.0;
const HEADING_MARGIN_BOTTOM: f64 = 4.0;
const BULLET: &str = "\u{2022}";

/// Elements that carry a heading title and introduce a nesting level.
const HEADING_ELEMENTS: &[&str] = &[
    "clause",
    "section",
    "part",
    "annex",
    "appendix",
    "chapter",
    "foreword",
    "introduction",
    "references",
];

/// Metadata containers that are never rendered as document content.
const SKIPPED_CONTAINERS: &[&str] = &[
    "bibdata",
    "localized-strings",
    "metanorma-extension",
    "boilerplate",
];

/// Block-level elements that must not be flattened into inline text.
const SKIPPED_INLINE: &[&str] = &[
    "ul",
    "ol",
    "dl",
    "table",
    "figure",
    "note",
    "example",
    "termnote",
    "formula",
    "clause",
    "section",
    "part",
    "annex",
    "appendix",
    "chapter",
    "foreword",
    "introduction",
    "references",
    "bibitem",
    "fmt-footnote-container",
];

/// Elements that walkers treat as block structure rather than inline runs.
const BLOCK_ELEMENTS: &[&str] = &[
    "p",
    "ul",
    "ol",
    "li",
    "dl",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "figure",
    "note",
    "example",
    "termnote",
    "pre",
    "sourcecode",
    "formula",
    "bibitem",
];

struct Builder {
    base_style: TextStyle,
    flowables: Vec<TextFlowable>,
    diagnostics: Vec<Diagnostic>,
}

impl Builder {
    fn new(base_style: &TextStyle) -> Self {
        Self {
            base_style: base_style.clone(),
            flowables: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn finish(self) -> MetanormaBuild {
        MetanormaBuild {
            flowables: self.flowables,
            diagnostics: self.diagnostics,
        }
    }

    fn walk_root(&mut self, root: &Element) {
        for child in &root.children {
            let Node::Element(element) = child else {
                continue;
            };
            if element.name == "title" {
                let text = flatten_inline(element);
                if !text.is_empty() {
                    let flowable = flowable_for(text, self.title_style(), Some(element));
                    self.flowables.push(flowable);
                }
            } else {
                self.walk_block(element, 0);
            }
        }
    }

    fn walk_block(&mut self, element: &Element, heading_depth: usize) {
        let name = element.name.as_str();
        if SKIPPED_CONTAINERS.contains(&name) {
            return;
        }
        if HEADING_ELEMENTS.contains(&name) {
            self.walk_heading(element, heading_depth);
        } else if name == "p" {
            self.walk_paragraph(element, heading_depth);
        } else if name == "ul" {
            self.walk_list(element, false, heading_depth);
        } else if name == "ol" {
            self.walk_list(element, true, heading_depth);
        } else if name == "li" {
            self.walk_paragraph(element, heading_depth);
        } else {
            self.walk_unknown(element, heading_depth);
        }
    }

    fn walk_heading(&mut self, element: &Element, heading_depth: usize) {
        let level = heading_depth + 1;
        if let Some(title) = heading_title(element) {
            let text = flatten_inline(title);
            if !text.is_empty() {
                let flowable = flowable_for(text, self.heading_style(level), Some(element));
                self.flowables.push(flowable);
            }
        }
        for child in &element.children {
            let Node::Element(inner) = child else {
                continue;
            };
            if matches!(
                inner.name.as_str(),
                "title" | "fmt-title" | "fmt-xref-label"
            ) {
                continue;
            }
            self.walk_block(inner, level);
        }
    }

    fn walk_paragraph(&mut self, element: &Element, heading_depth: usize) {
        let text = flatten_inline(element);
        if !text.is_empty() {
            let flowable = flowable_for(text, self.base_style.clone(), Some(element));
            self.flowables.push(flowable);
        }
        for child in &element.children {
            let Node::Element(inner) = child else {
                continue;
            };
            if inner.name != "p" && is_block_element(&inner.name) {
                self.walk_block(inner, heading_depth);
            }
        }
    }

    fn walk_list(&mut self, element: &Element, ordered: bool, heading_depth: usize) {
        let mut number = 0usize;
        for child in &element.children {
            let Node::Element(item) = child else {
                continue;
            };
            if item.name != "li" {
                self.walk_block(item, heading_depth);
                continue;
            }
            number += 1;
            let text = flatten_inline(item);
            if !text.is_empty() {
                let prefix = if ordered {
                    format!("{number}. ")
                } else {
                    format!("{BULLET} ")
                };
                let flowable = flowable_for(
                    format!("{prefix}{text}"),
                    self.base_style.clone(),
                    Some(item),
                );
                self.flowables.push(flowable);
            }
            for nested in &item.children {
                let Node::Element(inner) = nested else {
                    continue;
                };
                match inner.name.as_str() {
                    "ul" => self.walk_list(inner, false, heading_depth),
                    "ol" => self.walk_list(inner, true, heading_depth),
                    "note" | "example" | "termnote" | "dl" | "table" | "figure" | "formula" => {
                        self.walk_block(inner, heading_depth);
                    }
                    _ => {}
                }
            }
        }
    }

    fn walk_unknown(&mut self, element: &Element, heading_depth: usize) {
        if !contains_block_descendant(element) {
            let text = flatten_inline(element);
            if !text.is_empty() {
                let flowable = flowable_for(text, self.base_style.clone(), Some(element));
                self.flowables.push(flowable);
            }
            return;
        }
        let mut pending = String::new();
        for child in &element.children {
            match child {
                Node::Text(text) => pending.push_str(text),
                Node::Element(inner) => {
                    self.flush_pending(&mut pending);
                    self.walk_block(inner, heading_depth);
                }
            }
        }
        self.flush_pending(&mut pending);
    }

    fn flush_pending(&mut self, pending: &mut String) {
        let text = collapse_whitespace(pending);
        pending.clear();
        if !text.is_empty() {
            self.flowables
                .push(flowable_for(text, self.base_style.clone(), None));
        }
    }

    fn title_style(&self) -> TextStyle {
        let mut style = self.base_style.clone();
        style.font_name = HEADING_FONT.to_string();
        style.font_size = self.base_style.font_size * TITLE_SIZE_FACTOR;
        style.margin_top = TITLE_MARGIN_TOP;
        style.margin_bottom = TITLE_MARGIN_BOTTOM;
        style
    }

    fn heading_style(&self, level: usize) -> TextStyle {
        let mut style = self.base_style.clone();
        let steps = level.saturating_sub(1) as f64;
        let size = self.base_style.font_size + HEADING_LEVEL1_DELTA - steps * HEADING_LEVEL_STEP;
        style.font_name = HEADING_FONT.to_string();
        style.font_size = size.max(MIN_HEADING_SIZE);
        style.margin_top = HEADING_MARGIN_TOP;
        style.margin_bottom = HEADING_MARGIN_BOTTOM;
        style
    }
}

fn heading_title(element: &Element) -> Option<&Element> {
    let mut fallback = None;
    for child in &element.children {
        let Node::Element(inner) = child else {
            continue;
        };
        if inner.name == "title" {
            return Some(inner);
        }
        if inner.name == "fmt-title" && fallback.is_none() {
            fallback = Some(inner);
        }
    }
    fallback
}

fn is_heading(name: &str) -> bool {
    HEADING_ELEMENTS.contains(&name)
}

fn is_block_element(name: &str) -> bool {
    is_heading(name) || BLOCK_ELEMENTS.contains(&name)
}

fn contains_block_descendant(element: &Element) -> bool {
    element.children.iter().any(|child| match child {
        Node::Element(inner) => is_block_element(&inner.name) || contains_block_descendant(inner),
        Node::Text(_) => false,
    })
}

fn flowable_for(text: String, style: TextStyle, anchor: Option<&Element>) -> TextFlowable {
    let run = ParagraphRun {
        text,
        font: Some(style.font_name.clone()),
        font_size: style.font_size,
        font_size_scale: 1.0,
        character_spacing: 0.0,
        word_spacing: 0.0,
    };
    let mut flowable = TextFlowable::new(vec![run], style);
    if let Some(id) = anchor.and_then(|element| element.attr("id")) {
        if !id.is_empty() {
            flowable = flowable.with_anchor_id(id);
        }
    }
    flowable
}

fn flatten_inline(element: &Element) -> String {
    let mut raw = String::new();
    collect_inline_text(element, &mut raw);
    collapse_whitespace(&raw)
}

fn collect_inline_text(element: &Element, out: &mut String) {
    for child in &element.children {
        match child {
            Node::Text(text) => out.push_str(text),
            Node::Element(inner) => {
                let name = inner.name.as_str();
                if SKIPPED_INLINE.contains(&name) {
                    continue;
                }
                if name == "tab" || name == "br" {
                    out.push(' ');
                    continue;
                }
                collect_inline_text(inner, out);
            }
        }
    }
}

fn collapse_whitespace(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for character in raw.chars() {
        if is_unicode_space(character) {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(character);
        }
    }
    out
}

fn is_unicode_space(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            '\u{00A0}' | '\u{1680}' | '\u{2000}'
                ..='\u{200B}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
        )
}
