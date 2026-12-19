//! Extracts block-level elements (notes, examples) nested inside paragraph
//! elements, mirroring Ruby `Arrolio::EmbeddedBlockExtractor`.
//!
//! XML parsing rides libleptris through the `leptris` crate's SAX face;
//! the extraction logic works over a generic [`Element`] tree so ancestry
//! checks do not need parent pointers.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use leptris::sax;

use crate::error::{ModelError, Result};

/// Elements whose descendants are treated as being inside a section and are
/// therefore skipped (Ruby `SECTION_NAMES`).
pub const SECTION_NAMES: [&str; 5] = ["clause", "terms", "definitions", "annex", "annex2"];

/// A minimal element tree node: tag name plus child elements.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Element {
    pub name: String,
    pub children: Vec<Element>,
}

impl Element {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            children: Vec::new(),
        }
    }

    pub fn with_child(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }

    /// Parses an XML document and returns its root element.
    pub fn parse(xml: &str) -> Result<Element> {
        let builder = Rc::new(RefCell::new(TreeBuilder::default()));
        let mut handler = sax::Handler::default();
        {
            let builder = Rc::clone(&builder);
            handler.start_element = Some(Box::new(move |qname, _| {
                builder.borrow_mut().start(qname);
            }));
        }
        {
            let builder = Rc::clone(&builder);
            handler.end_element = Some(Box::new(move |_| builder.borrow_mut().end()));
        }
        sax::parse(xml.as_bytes(), &mut handler)
            .map_err(|error| ModelError::Validation(format!("could not parse XML: {error}")))?;
        let mut builder = builder.borrow_mut();
        builder
            .root
            .take()
            .ok_or_else(|| ModelError::Validation("XML document has no root element".to_string()))
    }
}

#[derive(Default)]
struct TreeBuilder {
    stack: Vec<Element>,
    root: Option<Element>,
}

impl TreeBuilder {
    fn start(&mut self, qname: &str) {
        let name = qname
            .rsplit_once(':')
            .map(|(_, local)| local)
            .unwrap_or(qname);
        self.stack.push(Element::new(name));
    }

    fn end(&mut self) {
        if let Some(element) = self.stack.pop() {
            if let Some(parent) = self.stack.last_mut() {
                parent.children.push(element);
            } else {
                self.root = Some(element);
            }
        }
    }
}

/// An element-mapping rule entry: the Ruby hash's `content_type` key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElementMapping {
    pub content_type: Option<String>,
}

impl ElementMapping {
    pub fn new(content_type: impl Into<String>) -> Self {
        Self {
            content_type: Some(content_type.into()),
        }
    }
}

/// Adapter rules subset used by the extractor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rules {
    pub element_mapping: BTreeMap<String, ElementMapping>,
    pub block_level_elements: Option<Vec<String>>,
}

impl Rules {
    pub fn embedded_block_names(&self) -> Vec<String> {
        let Some(block_level) = &self.block_level_elements else {
            return Vec::new();
        };
        block_level
            .iter()
            .filter(|name| self.element_mapping.contains_key(name.as_str()))
            .cloned()
            .collect()
    }
}

/// Ruby `Arrolio::EmbeddedBlockExtractor`: walks descendants of the root
/// element, invoking the converter-registered handler for block-level
/// elements that are not inside a section element.
#[derive(Debug, Clone)]
pub struct EmbeddedBlockExtractor<C> {
    rules: Rules,
    converters: BTreeMap<String, C>,
}

impl<C> EmbeddedBlockExtractor<C> {
    pub fn new(rules: Rules, converters: BTreeMap<String, C>) -> Self {
        Self { rules, converters }
    }

    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    pub fn extract<F, R>(&self, root: &Element, mut visit: F) -> Vec<R>
    where
        F: FnMut(&C, &Element, &ElementMapping) -> Vec<R>,
    {
        let block_names = self.rules.embedded_block_names();
        let mut blocks = Vec::new();
        if block_names.is_empty() {
            return blocks;
        }
        let mut ancestors: Vec<&Element> = Vec::new();
        walk(
            root,
            &self.rules,
            &self.converters,
            &block_names,
            &mut ancestors,
            &mut visit,
            &mut blocks,
        );
        blocks
    }
}

fn walk<'a, C, F, R>(
    node: &'a Element,
    rules: &Rules,
    converters: &BTreeMap<String, C>,
    block_names: &[String],
    ancestors: &mut Vec<&'a Element>,
    visit: &mut F,
    blocks: &mut Vec<R>,
) where
    F: FnMut(&C, &Element, &ElementMapping) -> Vec<R>,
{
    for child in &node.children {
        let inside_section = ancestors
            .iter()
            .any(|ancestor| SECTION_NAMES.contains(&ancestor.name.as_str()));
        if !inside_section && block_names.iter().any(|name| name == &child.name) {
            if let Some(mapping) = rules.element_mapping.get(&child.name) {
                if let Some(content_type) = &mapping.content_type {
                    if let Some(converter) = converters.get(content_type) {
                        blocks.extend(visit(converter, child, mapping));
                    }
                }
            }
        }
        ancestors.push(child);
        walk(
            child,
            rules,
            converters,
            block_names,
            ancestors,
            visit,
            blocks,
        );
        ancestors.pop();
    }
}
