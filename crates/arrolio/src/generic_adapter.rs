//! Generic, configuration-driven XML adapter mirroring Ruby
//! `Arrolio::GenericAdapter` and its conversion seams.
//!
//! Reads declarative rules (the flavor's `adapter_rules.yml`) that describe
//! how to turn a document format's presentation XML into a runtime
//! [`Document`]. Every XML element/attribute the adapter touches is named in
//! the rules' `selectors` block (merged over [`DEFAULT_SELECTORS`]); no
//! flavor vocabulary is hard-coded here.
//!
//! XML parsing rides libleptris through the `leptris` crate's SAX face into
//! an arena tree with parent links, text nodes, attributes and qnames (qnames
//! are preserved so inline MathML/SVG subtrees re-serialize like REXML).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use leptris::sax;
use serde_json::{Map, Value};

use crate::content_model::{
    BaselineShift, BibliographyItem, Document, Example, FigureGroup, Footnote, Image, InlineRun,
    List, ListItem, Metadata, Node, Note, Paragraph, Preformatted, Section, Table, TableCell,
    TableRow, TermEntry,
};
use crate::embedded_block_extractor::SECTION_NAMES;
use crate::error::{ModelError, Result};
use crate::layout_spec::LayoutSpec;

/// Ruby `GenericAdapter::DEFAULT_SELECTORS`: conventional selectors used
/// when a flavor's rules do not override them.
pub const DEFAULT_SELECTORS: &[(&str, &[&str])] = &[
    ("heading", &["fmt-title"]),
    ("heading_depth_attribute", &["depth"]),
    ("list_item", &["li"]),
    ("list_item_label", &["fmt-name"]),
    ("paragraph", &["p"]),
    ("term_number", &["fmt-name"]),
    ("term_preferred", &["fmt-preferred"]),
    ("term_definition", &["fmt-definition"]),
    ("term_source", &["fmt-termsource"]),
    ("note_label", &["fmt-name"]),
    ("figure_image", &["image"]),
    ("figure_caption", &["fmt-name"]),
    ("figure_caption_fallback", &["name"]),
    ("table_row", &["tr"]),
    ("table_cell", &["td", "th"]),
    ("table_header", &["thead"]),
    ("table_body", &["tbody"]),
    ("biblio_tag", &["biblio-tag"]),
    ("biblio_formattedref", &["formattedref"]),
    ("image_src_attribute", &["src"]),
    ("image_alt_attribute", &["alt"]),
    ("id_attribute", &["id"]),
    ("autonum_class", &["fmt-autonum-delim"]),
    ("stem", &["stem"]),
    ("stem_formatted", &["fmt-stem"]),
    ("math", &["math"]),
    ("preface_container", &["preface"]),
    ("preface_children", &["clause", "foreword"]),
    ("bibliography_container", &["bibliography"]),
    ("bibliography_reference", &["references"]),
    ("bibliography_item", &["bibitem"]),
    ("fallback_title", &["title"]),
    ("span", &["span"]),
    ("tab_inline", &["tab"]),
    ("break_inline", &["br"]),
];

/// Ruby `GenericAdapter::CONVERTER_REGISTRY`: `content_type` ->
/// converter method name. Adding a content type = adding one entry plus a
/// converter method.
pub const CONVERTER_REGISTRY: &[(&str, &str)] = &[
    ("section", "convert_section"),
    ("paragraph", "convert_paragraph"),
    ("table", "convert_table"),
    ("figure", "convert_figure"),
    ("list", "convert_list"),
    ("term", "convert_term"),
    ("note", "convert_note"),
    ("example", "convert_example"),
    ("preformatted", "convert_preformatted"),
];

/// Ruby `GenericAdapter::XREF_ELEMENTS`: heading walks skip cross-reference
/// subtrees so their autonums are not mistaken for the heading number.
pub const XREF_ELEMENTS: [&str; 3] = ["fmt-xref-label", "fmt-xref", "xref"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum SelectorValue {
    One(String),
    Many(Vec<String>),
}

/// Generic, configuration-driven XML adapter.
#[derive(Debug, Clone)]
pub struct GenericAdapter {
    rules: Value,
    layout_spec: Option<LayoutSpec>,
    selectors: BTreeMap<String, SelectorValue>,
}

impl GenericAdapter {
    /// Builds an adapter from parsed rules (a JSON/YAML mapping) and an
    /// optional layout spec.
    pub fn new(rules: Value, layout_spec: Option<LayoutSpec>) -> Result<Self> {
        if !rules.is_object() {
            return Err(ModelError::Validation(
                "adapter rules must be a YAML/JSON mapping".to_string(),
            ));
        }
        let mut selectors: BTreeMap<String, SelectorValue> = DEFAULT_SELECTORS
            .iter()
            .map(|(key, values)| {
                let value = if values.len() == 1 {
                    SelectorValue::One(values[0].to_string())
                } else {
                    SelectorValue::Many(values.iter().map(|value| (*value).to_string()).collect())
                };
                ((*key).to_string(), value)
            })
            .collect();
        if let Some(Value::Object(overrides)) = rules.get("selectors") {
            for (key, value) in overrides {
                if is_falsy(value) {
                    selectors.remove(key);
                } else if let Value::Array(items) = value {
                    selectors.insert(
                        key.clone(),
                        SelectorValue::Many(items.iter().map(scalar_to_string).collect()),
                    );
                } else {
                    selectors.insert(key.clone(), SelectorValue::One(scalar_to_string(value)));
                }
            }
        }
        Ok(Self {
            rules,
            layout_spec,
            selectors,
        })
    }

    /// Builds an adapter from parsed rules without a layout spec.
    pub fn from_value(rules: Value) -> Result<Self> {
        Self::new(rules, None)
    }

    /// Builds an adapter from adapter-rules YAML text.
    pub fn from_yaml(yaml: &str) -> Result<Self> {
        Self::new(crate::style::parse_yaml(yaml)?, None)
    }

    /// Builds an adapter from an adapter-rules YAML file path.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let source = std::fs::read_to_string(path).map_err(|error| {
            ModelError::Validation(format!(
                "could not read adapter rules {}: {error}",
                path.display()
            ))
        })?;
        Self::from_yaml(&source)
    }

    /// Builds an adapter from YAML text with an optional layout spec.
    pub fn from_yaml_with_layout_spec(yaml: &str, layout_spec: Option<LayoutSpec>) -> Result<Self> {
        Self::new(crate::style::parse_yaml(yaml)?, layout_spec)
    }

    pub fn with_layout_spec(mut self, layout_spec: LayoutSpec) -> Self {
        self.layout_spec = Some(layout_spec);
        self
    }

    pub fn rules(&self) -> &Value {
        &self.rules
    }

    pub fn layout_spec(&self) -> Option<&LayoutSpec> {
        self.layout_spec.as_ref()
    }

    /// Converts presentation XML into a runtime [`Document`].
    pub fn convert(&self, xml: &str) -> Result<Document> {
        let tree = XmlTree::parse(xml)?;
        let root = tree.root.ok_or_else(|| {
            ModelError::Validation("XML document has no root element".to_string())
        })?;
        let conversion = Conversion {
            adapter: self,
            tree,
        };
        Ok(conversion.convert_document(root))
    }

    fn selector(&self, key: &str) -> Option<&SelectorValue> {
        self.selectors.get(key)
    }

    fn selector_str(&self, key: &str) -> Option<&str> {
        match self.selector(key) {
            Some(SelectorValue::One(value)) => Some(value),
            _ => None,
        }
    }

    /// Ruby `Array(selector)` semantics: a string is a one-element list.
    fn selector_names(&self, key: &str) -> Vec<&str> {
        match self.selector(key) {
            Some(SelectorValue::One(value)) => vec![value.as_str()],
            Some(SelectorValue::Many(values)) => values.iter().map(String::as_str).collect(),
            None => Vec::new(),
        }
    }

    fn selector_present(&self, key: &str) -> bool {
        self.selector(key).is_some()
    }

    fn rules_object(&self, key: &str) -> Option<&Map<String, Value>> {
        self.rules.get(key).and_then(Value::as_object)
    }

    /// Ruby `rules[key].to_a` for string lists.
    fn rules_string_list(&self, key: &str) -> Vec<String> {
        match self.rules.get(key) {
            Some(Value::Array(items)) => items.iter().map(scalar_to_string).collect(),
            Some(Value::String(text)) => vec![text.clone()],
            _ => Vec::new(),
        }
    }

    fn rules_dig(&self, path: &[&str]) -> Option<&Value> {
        let mut current = &self.rules;
        for key in path {
            current = current.as_object()?.get(*key)?;
        }
        Some(current)
    }
}

// ---------------------------------------------------------------------------
// XML arena tree
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct XmlNode {
    /// Local name (namespace prefix stripped), matching REXML `Element#name`.
    name: String,
    /// Original qualified name, preserved for serialization.
    qname: String,
    attributes: Vec<(String, String)>,
    children: Vec<XmlChild>,
    parent: Option<usize>,
}

#[derive(Debug)]
enum XmlChild {
    Element(usize),
    Text(String),
}

#[derive(Debug, Default)]
struct XmlTree {
    nodes: Vec<XmlNode>,
    root: Option<usize>,
}

impl XmlTree {
    fn parse(xml: &str) -> Result<Self> {
        let builder = Rc::new(RefCell::new(TreeBuilder::default()));
        let mut handler = sax::Handler::default();
        {
            let builder = Rc::clone(&builder);
            handler.start_prefix_mapping = Some(Box::new(move |prefix, uri| {
                builder.borrow_mut().start_prefix_mapping(prefix, uri);
            }));
        }
        {
            let builder = Rc::clone(&builder);
            handler.start_element = Some(Box::new(move |qname, attributes| {
                builder.borrow_mut().start(qname, attributes);
            }));
        }
        {
            let builder = Rc::clone(&builder);
            handler.characters = Some(Box::new(move |text| builder.borrow_mut().text(text)));
        }
        {
            let builder = Rc::clone(&builder);
            handler.cdata = Some(Box::new(move |text| builder.borrow_mut().text(text)));
        }
        {
            let builder = Rc::clone(&builder);
            handler.end_element = Some(Box::new(move |_| builder.borrow_mut().end()));
        }
        sax::parse(xml.as_bytes(), &mut handler)
            .map_err(|error| ModelError::Validation(format!("could not parse XML: {error}")))?;
        let mut builder = builder.borrow_mut();
        if builder.root.is_none() {
            return Err(ModelError::Validation(
                "XML document has no root element".to_string(),
            ));
        }
        Ok(XmlTree {
            nodes: std::mem::take(&mut builder.nodes),
            root: builder.root,
        })
    }
}

#[derive(Default)]
struct TreeBuilder {
    nodes: Vec<XmlNode>,
    stack: Vec<usize>,
    root: Option<usize>,
    pending_ns: Vec<(String, String)>,
}

impl TreeBuilder {
    fn start_prefix_mapping(&mut self, prefix: &str, uri: &str) {
        self.pending_ns.push((prefix.to_string(), uri.to_string()));
    }

    fn start(&mut self, qname: &str, attributes: &[(String, String)]) {
        let mut merged = Vec::new();
        for (prefix, uri) in self.pending_ns.drain(..) {
            let key = if prefix.is_empty() {
                "xmlns".to_string()
            } else {
                format!("xmlns:{prefix}")
            };
            if !attributes.iter().any(|(name, _)| name == &key) {
                merged.push((key, uri));
            }
        }
        merged.extend(attributes.iter().cloned());

        let id = self.nodes.len();
        let name = qname
            .rsplit_once(':')
            .map(|(_, local)| local)
            .unwrap_or(qname)
            .to_string();
        let parent = self.stack.last().copied();
        self.nodes.push(XmlNode {
            name,
            qname: qname.to_string(),
            attributes: merged,
            children: Vec::new(),
            parent,
        });
        if let Some(parent_id) = parent {
            self.nodes[parent_id].children.push(XmlChild::Element(id));
        } else if self.root.is_none() {
            self.root = Some(id);
        }
        self.stack.push(id);
    }

    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let Some(&current) = self.stack.last() else {
            return;
        };
        let children = &mut self.nodes[current].children;
        if let Some(XmlChild::Text(existing)) = children.last_mut() {
            existing.push_str(text);
        } else {
            children.push(XmlChild::Text(text.to_string()));
        }
    }

    fn end(&mut self) {
        self.stack.pop();
    }
}

// ---------------------------------------------------------------------------
// Conversion (adapter + parsed tree)
// ---------------------------------------------------------------------------

struct Conversion<'a> {
    adapter: &'a GenericAdapter,
    tree: XmlTree,
}

impl<'a> Conversion<'a> {
    fn convert_document(&self, root: usize) -> Document {
        let metadata = self.extract_metadata(root);
        let sections = self.extract_sections(root);
        let preface = self.extract_preface(root);
        let bibliography = self.extract_bibliography(root);
        let cover = self.extract_cover(root);
        let footnotes = self.extract_footnotes(root);
        let title_block = self.extract_title_block(root);

        let mut document = Document::new(metadata, sections)
            .with_preface(preface)
            .with_bibliography(bibliography)
            .with_footnotes(footnotes);
        if let Some(cover) = cover {
            document = document.with_cover(cover);
        }
        if let Some(title_block) = title_block {
            document = document.with_title_block(title_block);
        }
        document
    }

    // ---- tree helpers ----

    fn name(&self, id: usize) -> &str {
        &self.tree.nodes[id].name
    }

    fn parent(&self, id: usize) -> Option<usize> {
        self.tree.nodes[id].parent
    }

    fn attr(&self, id: usize, name: &str) -> Option<&str> {
        self.tree.nodes[id]
            .attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn element_id(&self, id: usize) -> Option<String> {
        let attr_name = self.adapter.selector_str("id_attribute")?;
        self.attr(id, attr_name).map(str::to_string)
    }

    /// Selector string or `""` (Ruby passes `nil` selectors to `find_first`,
    /// where `nil.to_s.split` yields no segments and returns the parent).
    fn selector(&self, key: &str) -> &str {
        self.adapter.selector_str(key).unwrap_or("")
    }

    fn direct_children(&self, parent: usize) -> Vec<usize> {
        self.tree.nodes[parent]
            .children
            .iter()
            .filter_map(|child| match child {
                XmlChild::Element(id) => Some(*id),
                XmlChild::Text(_) => None,
            })
            .collect()
    }

    /// Ruby `REXML::Element#each_recursive`: all descendant elements in
    /// document (pre)order, excluding `node` itself.
    fn descendants(&self, node: usize) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect_descendants(node, &mut out);
        out
    }

    fn collect_descendants(&self, node: usize, out: &mut Vec<usize>) {
        for child in self.direct_children(node) {
            out.push(child);
            self.collect_descendants(child, out);
        }
    }

    fn find_direct_child(&self, parent: Option<usize>, name: Option<&str>) -> Option<usize> {
        let parent = parent?;
        let name = name?;
        self.direct_children(parent)
            .into_iter()
            .find(|&id| self.name(id) == name)
    }

    fn each_child(&self, parent: usize, name: Option<&str>) -> Vec<usize> {
        let Some(name) = name else {
            return Vec::new();
        };
        self.direct_children(parent)
            .into_iter()
            .filter(|&id| self.name(id) == name)
            .collect()
    }

    /// Ruby `find_first`: `/`-separated child path with optional
    /// `[@attr='value']` predicates. Returns the first match in document
    /// order.
    fn find_first(&self, parent: Option<usize>, path: &str) -> Option<usize> {
        let parent = parent?;
        let mut nodes = vec![parent];
        for segment in ruby_split(path, '/') {
            let (name, predicates) = parse_segment(segment);
            let mut next = Vec::new();
            for node in nodes {
                for child in self.direct_children(node) {
                    if !name.is_some_and(|name| self.name(child) == name) {
                        continue;
                    }
                    if predicates
                        .iter()
                        .all(|(attr, value)| self.attr(child, attr) == Some(value.as_str()))
                    {
                        next.push(child);
                    }
                }
            }
            nodes = next;
            if nodes.is_empty() {
                break;
            }
        }
        nodes.into_iter().next()
    }

    fn sibling_exists(&self, parent: Option<usize>, name: Option<&str>) -> bool {
        let Some(parent) = parent else {
            return false;
        };
        let Some(name) = name else {
            return false;
        };
        self.direct_children(parent)
            .into_iter()
            .any(|id| self.name(id) == name)
    }

    fn text_of(&self, elem: Option<usize>) -> String {
        let Some(id) = elem else {
            return String::new();
        };
        ruby_strip(&self.collect_text(id))
    }

    fn collect_text(&self, id: usize) -> String {
        let mut out = String::new();
        self.collect_text_into(id, &mut out);
        out
    }

    fn collect_text_into(&self, id: usize, out: &mut String) {
        for child in &self.tree.nodes[id].children {
            match child {
                XmlChild::Text(text) => out.push_str(text),
                XmlChild::Element(child_id) => self.collect_text_into(*child_id, out),
            }
        }
    }

    /// Text content of `id` excluding the subtrees rooted at any element
    /// named in `skip`, normalized like inline text.
    fn visible_text_excluding(&self, id: usize, skip: &[&str]) -> String {
        let mut raw = String::new();
        self.collect_visible_text(id, skip, &mut raw);
        ruby_strip(&normalize_text(&raw))
    }

    /// True when `elem`'s parent carries a formatted `semx` copy for the
    /// same element kind (`<semx element="…">` sibling).
    fn formatted_copy_sibling(&self, elem: usize, element_name: &str) -> bool {
        let Some(parent) = self.parent(elem) else {
            return false;
        };
        self.direct_children(parent).into_iter().any(|sibling| {
            sibling != elem
                && self.name(sibling) == "semx"
                && self.attr(sibling, "element") == Some(element_name)
        })
    }

    fn collect_visible_text(&self, id: usize, skip: &[&str], out: &mut String) {
        for child in &self.tree.nodes[id].children {
            match child {
                XmlChild::Text(text) => out.push_str(text),
                XmlChild::Element(child_id) => {
                    if skip
                        .iter()
                        .any(|name| !name.is_empty() && self.name(*child_id) == *name)
                    {
                        continue;
                    }
                    self.collect_visible_text(*child_id, skip, out);
                }
            }
        }
    }

    fn serialize_element(&self, id: usize) -> String {
        let mut out = String::new();
        self.serialize_into(id, &mut out);
        out
    }

    fn serialize_into(&self, id: usize, out: &mut String) {
        let node = &self.tree.nodes[id];
        out.push('<');
        out.push_str(&node.qname);
        for (key, value) in &node.attributes {
            out.push(' ');
            out.push_str(key);
            out.push_str("='");
            out.push_str(&escape_xml(value));
            out.push('\'');
        }
        if node.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for child in &node.children {
            match child {
                XmlChild::Text(text) => out.push_str(&escape_xml(text)),
                XmlChild::Element(child_id) => self.serialize_into(*child_id, out),
            }
        }
        out.push_str("</");
        out.push_str(&node.qname);
        out.push('>');
    }

    // ---- metadata ----

    fn extract_metadata(&self, root: usize) -> Metadata {
        let mut result = Metadata::new();
        let config = self.adapter.rules_object("metadata");
        let bibdata_path = string_or_default(config, "root", "bibdata");
        let Some(bibdata) = self.find_first(Some(root), &bibdata_path) else {
            return result;
        };
        if let Some(fields) = config
            .and_then(|config| config.get("fields"))
            .and_then(Value::as_object)
        {
            for (key, xpath_value) in fields {
                let xpath = scalar_to_string(xpath_value);
                let value = self.text_of(self.find_first(Some(bibdata), &xpath));
                if !value.is_empty() {
                    result.insert(key.clone(), Value::String(value));
                }
            }
        }
        derive_metadata_fields(&mut result);
        result
    }

    fn extract_cover(&self, root: usize) -> Option<Metadata> {
        let metadata = self.extract_metadata(root);
        let config = self.adapter.rules_object("cover");
        let fields: Vec<String> = match config.and_then(|config| config.get("fields")) {
            Some(Value::Array(items)) => items.iter().map(scalar_to_string).collect(),
            Some(value) if !is_falsy(value) => vec![scalar_to_string(value)],
            _ => ["docidentifier", "edition", "title_main", "title_part"]
                .iter()
                .map(|field| (*field).to_string())
                .collect(),
        };
        let mut result = Metadata::new();
        for field in fields {
            if let Some(value) = metadata.get(&field) {
                result.insert(field, value.clone());
            }
        }
        if result.is_empty() {
            None
        } else {
            Some(result)
        }
    }

    // ---- sections / preface / bibliography / title block ----

    fn map_element_content_type(&self, name: &str) -> Option<String> {
        self.adapter
            .rules_object("element_mapping")
            .and_then(|mapping| mapping.get(name))
            .and_then(Value::as_object)
            .and_then(|entry| entry.get("content_type"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    fn extract_sections(&self, root: usize) -> Vec<Section> {
        let config = self.adapter.rules_object("sections");
        let container = string_or_default(config, "container", "sections");
        let Some(sections_elem) = self.find_first(Some(root), &container) else {
            return Vec::new();
        };
        let mut sections = Vec::new();
        for child in self.direct_children(sections_elem) {
            if self.map_element_content_type(self.name(child)).as_deref() == Some("section") {
                sections.push(self.convert_clause(child, "body"));
            }
        }
        sections
    }

    fn extract_preface(&self, root: usize) -> Vec<Section> {
        let Some(preface_elem) = self.find_first(Some(root), self.selector("preface_container"))
        else {
            return Vec::new();
        };
        let names: Vec<String> = self
            .adapter
            .selector_names("preface_children")
            .into_iter()
            .map(str::to_string)
            .collect();
        let mut result = Vec::new();
        for child in self.direct_children(preface_elem) {
            if names.iter().any(|name| name == self.name(child)) {
                result.push(self.convert_clause(child, "preface"));
            }
        }
        result
    }

    fn extract_bibliography(&self, root: usize) -> Vec<Section> {
        let Some(biblio_elem) =
            self.find_first(Some(root), self.selector("bibliography_container"))
        else {
            return Vec::new();
        };
        let reference_name = self
            .adapter
            .selector_str("bibliography_reference")
            .map(str::to_string);
        let item_name = self
            .adapter
            .selector_str("bibliography_item")
            .map(str::to_string);
        let mut result = Vec::new();
        for child in self.direct_children(biblio_elem) {
            if reference_name.as_deref() != Some(self.name(child)) {
                continue;
            }
            let mut items = Vec::new();
            for bi in self.each_child(child, item_name.as_deref()) {
                items.extend(self.convert_bibitem(bi));
            }
            let title_style = self.title_style_for("bibliography", 1);
            let section = Section::new()
                .with_title("Bibliography")
                .with_children(items)
                .with_style_id("section_body_1")
                .with_title_style_id(title_style);
            result.push(section);
        }
        result
    }

    fn extract_title_block(&self, root: usize) -> Option<Paragraph> {
        let config = self.adapter.rules_object("sections");
        let container = string_or_default(config, "container", "sections");
        let sections_elem = self.find_first(Some(root), &container)?;
        let para_name = self.adapter.selector_str("paragraph")?;
        for child in self.direct_children(sections_elem) {
            if self.name(child) != para_name {
                continue;
            }
            let Some(style) = self.paragraph_style_value(child) else {
                continue;
            };
            let runs = self.title_block_runs(root);
            let mut paragraph = Paragraph::new(runs).with_style_id(style);
            if let Some(id) = self.element_id(child) {
                paragraph = paragraph.with_id(id);
            }
            return Some(paragraph);
        }
        None
    }

    fn title_block_runs(&self, root: usize) -> Vec<InlineRun> {
        let metadata = self.extract_metadata(root);
        let part = metadata
            .get("part_number")
            .map(value_string)
            .unwrap_or_default();
        let title_part = metadata
            .get("title_part")
            .map(value_string)
            .unwrap_or_default();
        let mut locality = self
            .adapter
            .rules_dig(&["i18n", "locality_part"])
            .map(scalar_to_string)
            .unwrap_or_default();
        if locality.is_empty() {
            locality = "Part".to_string();
        }
        let prefix = metadata
            .get("title_part_prefix")
            .map(value_string)
            .unwrap_or_default();
        let text = if part.is_empty() && title_part.is_empty() {
            String::new()
        } else if !part.is_empty() {
            ruby_strip(&format!("{locality} {part} - {title_part}"))
        } else if !prefix.is_empty() && !title_part.is_empty() {
            ruby_strip(&format!("{prefix} - {title_part}"))
        } else if !prefix.is_empty() {
            ruby_strip(&prefix)
        } else {
            title_part
        };
        vec![InlineRun::new(text).with_style_id("doc_title")]
    }

    fn title_style_for(&self, context: &str, level: u32) -> String {
        let key = format!("{context}_{level}");
        if let Some(value) = self.adapter.rules_dig(&["title_styles", key.as_str()]) {
            if !is_falsy(value) {
                return scalar_to_string(value);
            }
        }
        format!("heading_{level}")
    }

    fn paragraph_style_value(&self, elem: usize) -> Option<String> {
        let class = self.attr(elem, "class")?;
        let map = self.adapter.rules_object("paragraph_styles")?;
        map.get(class)
            .filter(|value| !is_falsy(value))
            .map(scalar_to_string)
    }

    fn paragraph_style(&self, elem: usize) -> String {
        self.paragraph_style_value(elem)
            .unwrap_or_else(|| "body".to_string())
    }

    // ---- footnote extraction ----

    fn extract_footnotes(&self, root: usize) -> Vec<Footnote> {
        let container_name = self
            .adapter
            .selector_str("footnote_container")
            .map(str::to_string);
        let body_name = self
            .adapter
            .selector_str("footnote_body")
            .map(str::to_string);
        let marker_name = self
            .adapter
            .selector_str("footnote_marker")
            .map(str::to_string);
        if marker_name.is_none() && !(container_name.is_some() && body_name.is_some()) {
            return Vec::new();
        }

        let mut footnotes = Vec::new();
        let mut ids: Vec<String> = Vec::new();
        for elem in self.descendants(root) {
            let node_name = self.name(elem).to_string();
            if container_name.as_deref() == Some(node_name.as_str()) {
                let marker = self
                    .attr(elem, "id")
                    .map(str::to_string)
                    .or_else(|| {
                        marker_name
                            .as_deref()
                            .and_then(|name| self.attr(elem, name))
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                let body_path = body_name.as_deref().unwrap_or("");
                let mut body = Vec::new();
                if let Some(body_elem) = self.find_first(Some(elem), body_path) {
                    if let Some(para_name) = self.adapter.selector_str("paragraph") {
                        for child in self.direct_children(body_elem) {
                            if self.name(child) == para_name {
                                body.push(Node::Paragraph(self.convert_paragraph(child)));
                            }
                        }
                    }
                }
                if body.is_empty() {
                    continue;
                }
                let id = self.element_id(elem);
                if id_seen(&ids, &id) {
                    continue;
                }
                if let Some(value) = &id {
                    ids.push(value.clone());
                }
                let mut footnote = Footnote::new(marker, body);
                if let Some(value) = id {
                    footnote = footnote.with_id(value);
                }
                footnotes.push(footnote);
            } else if marker_name.as_deref() == Some(node_name.as_str()) {
                let id = self
                    .attr(elem, "id")
                    .map(str::to_string)
                    .or_else(|| self.element_id(elem));
                if id_seen(&ids, &id) {
                    continue;
                }
                let marker = self
                    .attr(elem, "reference")
                    .map(str::to_string)
                    .or_else(|| id.clone())
                    .unwrap_or_default();
                let body = self.footnote_body_paragraphs(elem);
                if body.is_empty() {
                    continue;
                }
                if let Some(value) = &id {
                    ids.push(value.clone());
                }
                let mut footnote = Footnote::new(marker, body);
                if let Some(value) = id {
                    footnote = footnote.with_id(value);
                }
                footnotes.push(footnote);
            }
        }
        footnotes
    }

    fn footnote_body_paragraphs(&self, elem: usize) -> Vec<Node> {
        let mut paragraphs = Vec::new();
        if let Some(para_name) = self.adapter.selector_str("paragraph") {
            for child in self.direct_children(elem) {
                if self.name(child) == para_name {
                    paragraphs.push(Node::Paragraph(self.convert_paragraph(child)));
                }
            }
        }
        paragraphs
    }

    fn extract_footnote_refs(&self, elem: usize) -> Vec<String> {
        let Some(marker_name) = self.adapter.selector_str("footnote_marker") else {
            return Vec::new();
        };
        let mut refs = Vec::new();
        for node in self.descendants(elem) {
            if self.name(node) != marker_name {
                continue;
            }
            let id = self
                .attr(node, "id")
                .map(str::to_string)
                .or_else(|| self.element_id(node))
                .unwrap_or_else(|| self.text_of(Some(node)));
            if !id.is_empty() {
                refs.push(id);
            }
        }
        refs
    }

    // ---- clause conversion ----

    fn convert_clause(&self, elem: usize, context: &str) -> Section {
        let (title, number) = self.extract_heading(elem);
        let children = self.convert_children(elem);
        let level = self.clause_level(elem, number.as_deref());
        let mut section = Section::new()
            .with_level(level)
            .with_children(children)
            .with_style_id(format!("section_body_{level}"))
            .with_title_style_id(self.title_style_for(context, level));
        if let Some(title) = title {
            section = section.with_title(title);
        }
        if let Some(number) = number {
            section = section.with_number(number);
        }
        if let Some(id) = self.element_id(elem) {
            section = section.with_id(id);
        }
        section
    }

    fn clause_level(&self, elem: usize, number: Option<&str>) -> u32 {
        let number_text = number.unwrap_or("");
        let dotted = ruby_split(number_text, '.').len();
        let starts_with_number_or_cap = number_text
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_digit() || ch.is_ascii_uppercase());
        if dotted > 1 && starts_with_number_or_cap {
            return dotted as u32;
        }
        let heading_name = self.adapter.selector_str("heading");
        let depth_attr = self.adapter.selector_str("heading_depth_attribute");
        let fmt_title = heading_name.and_then(|heading_name| {
            self.direct_children(elem)
                .into_iter()
                .find(|&id| self.name(id) == heading_name)
        });
        let depth = fmt_title
            .and_then(|id| depth_attr.and_then(|attr| self.attr(id, attr)))
            .map(crate::style::ruby_to_i)
            .unwrap_or(0);
        depth.clamp(1, i64::from(u32::MAX)) as u32
    }

    fn extract_heading(&self, clause: usize) -> (Option<String>, Option<String>) {
        let heading_source = self
            .adapter
            .rules_object("heading")
            .and_then(|config| config.get("source"))
            .filter(|value| !is_falsy(value))
            .map(scalar_to_string)
            .or_else(|| self.adapter.selector_str("heading").map(str::to_string));
        let compiled = heading_source.clone().unwrap_or_default();
        if let Some(heading_elem) = self.find_first(Some(clause), &compiled) {
            self.extract_from_heading(heading_elem)
        } else {
            let fallback = self.selector("fallback_title");
            let title = self.find_first(Some(clause), fallback);
            (title.map(|id| self.text_of(Some(id))), None)
        }
    }

    fn extract_from_heading(&self, heading_elem: usize) -> (Option<String>, Option<String>) {
        let mut parts: Vec<String> = Vec::new();
        let mut number_parts: Vec<String> = Vec::new();
        let mut title_parts: Vec<String> = Vec::new();
        let mut non_number_parts: Vec<String> = Vec::new();
        let autonum_class = self.adapter.selector_str("autonum_class");
        let autonum_delim_class = self
            .adapter
            .selector_str("autonum_delim_class")
            .unwrap_or("fmt-autonum-delim");
        let caption_label_class = self
            .adapter
            .selector_str("caption_label_class")
            .unwrap_or("fmt-caption-label");

        self.walk_heading_text(heading_elem, false, &mut |text, parent, in_title| {
            parts.push(text.to_string());
            let element_attr = parent.and_then(|id| self.attr(id, "element"));
            let parent_class = parent.and_then(|id| self.attr(id, "class"));
            if in_title {
                title_parts.push(text.to_string());
                non_number_parts.push(text.to_string());
            } else if element_attr == Some("autonum")
                || autonum_class.is_some_and(|class| parent_class == Some(class))
                || parent_class == Some(autonum_delim_class)
                || parent_class == Some(caption_label_class)
            {
                number_parts.push(text.to_string());
            } else if element_attr == Some("title") {
                title_parts.push(text.to_string());
                non_number_parts.push(text.to_string());
            } else {
                non_number_parts.push(text.to_string());
            }
        });

        let number_joined: String = number_parts
            .iter()
            .map(|part| ruby_strip(part))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("");
        let number = if number_joined.is_empty() {
            None
        } else {
            Some(number_joined)
        };

        let title = if !title_parts.is_empty() {
            Some(normalize_text(&ruby_strip(&title_parts.join(""))))
        } else if parts.iter().any(|part| part == "\t") {
            let joined = parts.join("");
            let mut split = joined.splitn(2, '\t');
            let _first = split.next();
            split.next().map(|part| normalize_text(&ruby_strip(part)))
        } else {
            Some(normalize_text(&ruby_strip(&non_number_parts.join(""))))
        }
        .filter(|title| !title.is_empty());

        (title, number)
    }

    /// Walks heading text nodes. `in_title` marks text inside the
    /// semantic `title` wrapper subtree (including nested inline content
    /// such as stems and cross-references) so it all counts as title
    /// text rather than heading-number or stray parts.
    fn walk_heading_text(
        &self,
        element: usize,
        in_title: bool,
        visit: &mut impl FnMut(&str, Option<usize>, bool),
    ) {
        let stem_name = self.adapter.selector_str("stem").map(str::to_string);
        let stem_formatted = self
            .adapter
            .selector_str("stem_formatted")
            .map(str::to_string);
        let math_text = self.adapter.selector_str("math_text").map(str::to_string);
        for child in &self.tree.nodes[element].children {
            match child {
                XmlChild::Text(text) => visit(text, Some(element), in_title),
                XmlChild::Element(id) => {
                    let id = *id;
                    let name = self.name(id);
                    let element_attr = self.attr(id, "element");
                    // Skip formatted label blocks and the plain xref
                    // mirror; the formatted `semx` cross-reference copy
                    // carries the visible reference text.
                    if name == "fmt-xref-label" || name == "xref" {
                        continue;
                    }
                    let node_in_title = in_title || element_attr == Some("title");
                    if stem_formatted.as_deref() == Some(name) {
                        if let Some(text) = self.heading_stem_text(id, math_text.as_deref()) {
                            visit(&text, Some(id), node_in_title);
                        }
                        continue;
                    }
                    if stem_name.as_deref() == Some(name) {
                        if !self.sibling_exists(self.parent(id), stem_formatted.as_deref()) {
                            if let Some(text) = self.heading_stem_text(id, math_text.as_deref()) {
                                visit(&text, Some(id), node_in_title);
                            }
                        }
                        continue;
                    }
                    self.walk_heading_text(id, node_in_title, visit);
                }
            }
        }
    }

    /// Plain-text representation of a stem for heading titles: the
    /// configured `math_text` (AsciiMath) descendant when present.
    fn heading_stem_text(&self, elem: usize, math_text: Option<&str>) -> Option<String> {
        let name = math_text?;
        let target = self
            .descendants(elem)
            .into_iter()
            .find(|&id| self.name(id) == name)?;
        let text = self.text_of(Some(target));
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    // ---- children dispatch ----

    fn convert_children(&self, parent: usize) -> Vec<Node> {
        let mut children = Vec::new();
        let mapping = self.adapter.rules_object("element_mapping");
        let skip = self.adapter.rules_string_list("skip_elements");
        for child in self.direct_children(parent) {
            let name = self.name(child).to_string();
            if skip.iter().any(|skipped| skipped == &name) {
                continue;
            }
            let Some(entry) = mapping
                .and_then(|mapping| mapping.get(&name))
                .and_then(Value::as_object)
            else {
                continue;
            };
            let Some(content_type) = entry.get("content_type").and_then(Value::as_str) else {
                continue;
            };
            if !CONVERTER_REGISTRY
                .iter()
                .any(|(registered, _)| *registered == content_type)
            {
                continue;
            }
            children.extend(self.dispatch_converter(content_type, child, entry));
            if content_type == "paragraph" {
                children.extend(self.extract_embedded_blocks(child));
            }
        }
        children
    }

    fn dispatch_converter(
        &self,
        converter: &str,
        child: usize,
        mapping_entry: &Map<String, Value>,
    ) -> Vec<Node> {
        match converter {
            "section" => vec![Node::Section(self.convert_section(child))],
            "paragraph" => vec![Node::Paragraph(self.convert_paragraph(child))],
            "table" => vec![Node::Table(self.convert_table(child))],
            "figure" => self.convert_figure(child),
            "list" => {
                let kind = mapping_kind(mapping_entry);
                vec![Node::List(self.convert_list(child, &kind))]
            }
            "term" => self.convert_term(child),
            "note" => self.convert_note(child),
            "example" => self.convert_example(child),
            "preformatted" => vec![Node::Preformatted(self.convert_preformatted(child))],
            _ => Vec::new(),
        }
    }

    fn extract_embedded_blocks(&self, elem: usize) -> Vec<Node> {
        let block_level = self.adapter.rules_string_list("block_level_elements");
        let Some(mapping) = self.adapter.rules_object("element_mapping") else {
            return Vec::new();
        };
        let block_names: Vec<&String> = block_level
            .iter()
            .filter(|name| mapping.contains_key(name.as_str()))
            .collect();
        if block_names.is_empty() {
            return Vec::new();
        }
        let mut blocks = Vec::new();
        for descendant in self.descendants(elem) {
            let name = self.name(descendant);
            if !block_names.iter().any(|block| block.as_str() == name) {
                continue;
            }
            if self.inside_section(descendant, elem) {
                continue;
            }
            let Some(entry_object) = mapping.get(name).and_then(Value::as_object) else {
                continue;
            };
            let Some(content_type) = entry_object.get("content_type").and_then(Value::as_str)
            else {
                continue;
            };
            if !CONVERTER_REGISTRY
                .iter()
                .any(|(registered, _)| *registered == content_type)
            {
                continue;
            }
            blocks.extend(self.dispatch_converter(content_type, descendant, entry_object));
        }
        blocks
    }

    fn inside_section(&self, descendant: usize, root: usize) -> bool {
        let mut ancestor = self.parent(descendant);
        while let Some(id) = ancestor {
            if id == root {
                break;
            }
            if SECTION_NAMES.contains(&self.name(id)) {
                return true;
            }
            ancestor = self.parent(id);
        }
        false
    }

    fn convert_preformatted(&self, child: usize) -> Preformatted {
        let text = self.text_of(Some(child));
        let lines: Vec<String> = if text.is_empty() {
            Vec::new()
        } else {
            text.split('\n').map(str::to_string).collect()
        };
        Preformatted::new(lines).with_style_id("preformatted")
    }

    fn convert_section(&self, child: usize) -> Section {
        self.convert_clause(child, "body")
    }

    // ---- paragraph ----

    fn convert_paragraph(&self, elem: usize) -> Paragraph {
        let runs = self.collect_inline_runs(elem, "inline", None, true);
        let refs = self.extract_footnote_refs(elem);
        let mut paragraph = Paragraph::new(runs)
            .with_style_id(self.paragraph_style(elem))
            .with_footnote_refs(refs);
        if let Some(id) = self.element_id(elem) {
            paragraph = paragraph.with_id(id);
        }
        paragraph
    }

    // ---- figure ----

    fn convert_figure(&self, elem: usize) -> Vec<Node> {
        let image = self.extract_figure_image(elem);
        let name = self
            .find_first(Some(elem), self.selector("figure_caption"))
            .or_else(|| self.find_first(Some(elem), self.selector("figure_caption_fallback")));
        let caption = name.and_then(|name_id| {
            let runs = self.collect_inline_runs(name_id, "inline", None, false);
            if runs.is_empty() {
                None
            } else {
                Some(Paragraph::new(runs).with_style_id("figure_caption"))
            }
        });
        if image.is_none() && caption.is_none() {
            return Vec::new();
        }
        let mut group = FigureGroup::new();
        if let Some(image) = image {
            group = group.with_image(image);
        }
        if let Some(caption) = caption {
            group = group.with_caption(caption);
        }
        if let Some(id) = self.element_id(elem) {
            group = group.with_id(id);
        }
        vec![Node::FigureGroup(group)]
    }

    fn extract_figure_image(&self, elem: usize) -> Option<Image> {
        let image_name = self.adapter.selector_str("figure_image");
        let image_elem = self.find_direct_child(Some(elem), image_name);

        if let Some(image_elem) = image_elem {
            let svg_elem = self
                .descendants(image_elem)
                .into_iter()
                .find(|&id| self.name(id) == "svg");
            if let Some(svg_elem) = svg_elem {
                let svg_xml = self.serialize_element(svg_elem);
                let (width, height) = self.svg_viewbox_dimensions(svg_elem);
                let mut image = Image::new(format!("inline-svg:{svg_xml}"));
                if let Some(width) = width {
                    image = image.with_width(width);
                }
                if let Some(height) = height {
                    image = image.with_height(height);
                }
                if let Some(id) = self.element_id(image_elem) {
                    image = image.with_id(id);
                }
                return Some(image);
            }

            let src = self
                .adapter
                .selector_str("image_src_attribute")
                .and_then(|attr_name| self.attr(image_elem, attr_name));
            let src = src?;
            if src.is_empty() {
                return None;
            }
            let mut image = Image::new(src);
            if let Some(alt) = self
                .adapter
                .selector_str("image_alt_attribute")
                .and_then(|attr_name| self.attr(image_elem, attr_name))
            {
                image = image.with_alt(alt);
            }
            if let Some(id) = self.element_id(image_elem) {
                image = image.with_id(id);
            }
            return Some(image);
        }

        let svg_elem = self
            .descendants(elem)
            .into_iter()
            .find(|&id| self.name(id) == "svg")?;
        let svg_xml = self.serialize_element(svg_elem);
        let (width, height) = self.svg_viewbox_dimensions(svg_elem);
        let mut image = Image::new(format!("inline-svg:{svg_xml}"));
        if let Some(width) = width {
            image = image.with_width(width);
        }
        if let Some(height) = height {
            image = image.with_height(height);
        }
        if let Some(id) = self.element_id(elem) {
            image = image.with_id(id);
        }
        Some(image)
    }

    fn svg_viewbox_dimensions(&self, svg_elem: usize) -> (Option<f64>, Option<f64>) {
        let Some(viewbox) = self.attr(svg_elem, "viewBox") else {
            return (None, None);
        };
        let parts = split_regex_whitespace(viewbox);
        if parts.len() != 4 {
            return (None, None);
        }
        let width = crate::style::ruby_to_f(parts[2]) * (72.0 / 96.0);
        let height = crate::style::ruby_to_f(parts[3]) * (72.0 / 96.0);
        if width > 0.0 {
            (Some(width), Some(height))
        } else {
            (None, None)
        }
    }

    // ---- term ----

    fn nested_in_term(&self, node: usize, boundary: usize) -> bool {
        let mut ancestor = self.parent(node);
        while let Some(id) = ancestor {
            if id == boundary {
                break;
            }
            if self.name(id) == "term" {
                return true;
            }
            ancestor = self.parent(id);
        }
        false
    }

    fn convert_term(&self, elem: usize) -> Vec<Node> {
        let number_elem = self.find_first(Some(elem), self.selector("term_number"));
        let number = number_elem
            .map(|id| ruby_strip(&self.text_of(Some(id))))
            .filter(|text| !text.is_empty());

        let preferred = self
            .find_first(Some(elem), self.selector("term_preferred"))
            .and_then(|preferred_elem| {
                let runs = self.collect_inline_runs(preferred_elem, "term", None, false);
                if runs.is_empty() {
                    None
                } else {
                    Some(Node::Paragraph(Paragraph::new(runs).with_style_id("term")))
                }
            });

        let mut definition: Vec<Node> = Vec::new();
        if let Some(definition_elem) = self.find_first(Some(elem), self.selector("term_definition"))
        {
            self.collect_definition_nodes(definition_elem, definition_elem, &mut definition);
        }

        let source = self
            .find_first(Some(elem), self.selector("term_source"))
            .and_then(|source_elem| {
                let runs = self.collect_inline_runs(source_elem, "bibitem", None, false);
                if runs.is_empty() {
                    None
                } else {
                    Some(Node::Paragraph(
                        Paragraph::new(runs).with_style_id("bibitem"),
                    ))
                }
            });

        let mut nested: Vec<Node> = Vec::new();
        let elem_name = self.name(elem).to_string();
        for child in self.direct_children(elem) {
            let child_name = self.name(child).to_string();
            if child_name == "termnote" {
                definition.extend(self.convert_note(child));
            } else if child_name == elem_name {
                nested.extend(self.convert_term(child));
            }
        }

        if number.is_none() && preferred.is_none() && definition.is_empty() && source.is_none() {
            return Vec::new();
        }

        let mut entry = TermEntry::new();
        if let Some(number) = number {
            entry = entry.with_number(number);
        }
        if let Some(preferred) = preferred {
            entry = entry.with_preferred(preferred);
        }
        entry = entry.with_definition(definition);
        if let Some(source) = source {
            entry = entry.with_source(source);
        }
        if let Some(id) = self.element_id(elem) {
            entry = entry.with_id(id);
        }
        let mut result = vec![Node::TermEntry(entry)];
        result.extend(nested);
        result
    }

    /// Collects a term definition's block content in document order:
    /// paragraphs and embedded lists (`ul`/`ol`/`dl`) under any wrapper
    /// element, skipping nested `<term>` subtrees (converted as their own
    /// entries) and paragraph descendants of lists.
    fn collect_definition_nodes(&self, parent: usize, boundary: usize, out: &mut Vec<Node>) {
        let para_name = self.adapter.selector_str("paragraph").map(str::to_string);
        for child in self.direct_children(parent) {
            let name = self.name(child).to_string();
            if name == "term" || self.nested_in_term(child, boundary) {
                continue;
            }
            if Some(name.as_str()) == para_name.as_deref() {
                out.push(Node::Paragraph(self.convert_paragraph(child)));
                out.extend(self.extract_embedded_blocks(child));
                continue;
            }
            if matches!(name.as_str(), "ul" | "ol" | "dl") {
                self.dispatch_list(child, out);
                continue;
            }
            self.collect_definition_nodes(child, boundary, out);
        }
    }

    // ---- note / example ----

    fn convert_note(&self, elem: usize) -> Vec<Node> {
        let label = self
            .find_first(Some(elem), self.selector("note_label"))
            .map(|id| ruby_strip(&self.text_of(Some(id))))
            .unwrap_or_default();
        let para_name = self.adapter.selector_str("paragraph").map(str::to_string);
        let mut body = Vec::new();
        for child in self.direct_children(elem) {
            let child_name = self.name(child).to_string();
            if Some(child_name.as_str()) == para_name.as_deref() {
                body.push(Node::Paragraph(self.convert_paragraph(child)));
                body.extend(self.extract_embedded_blocks(child));
            } else if child_name == "ul" || child_name == "ol" {
                self.dispatch_list(child, &mut body);
            }
        }
        if body.is_empty() {
            return Vec::new();
        }
        let mut note = Note::new(body).with_label(label);
        if let Some(id) = self.element_id(elem) {
            note = note.with_id(id);
        }
        vec![Node::Note(note)]
    }

    fn dispatch_list(&self, elem: usize, body: &mut Vec<Node>) {
        let kind = self
            .adapter
            .rules_object("element_mapping")
            .and_then(|mapping| mapping.get(self.name(elem)))
            .and_then(Value::as_object)
            .map(mapping_kind)
            .unwrap_or_else(|| "bullet".to_string());
        let list = self.convert_list(elem, &kind);
        body.push(Node::List(list));
    }

    fn convert_example(&self, elem: usize) -> Vec<Node> {
        let label_elem = self.find_first(Some(elem), self.selector("note_label"));
        let label = label_elem
            .and_then(|id| self.element_name_text(id))
            .or_else(|| label_elem.map(|id| ruby_strip(&self.text_of(Some(id)))))
            .unwrap_or_default();
        let para_name = self.adapter.selector_str("paragraph");
        let mut body = Vec::new();
        for child in self.direct_children(elem) {
            if para_name != Some(self.name(child)) {
                continue;
            }
            let paragraph = self.convert_paragraph(child);
            let Paragraph {
                inline_runs,
                id,
                footnote_refs,
                ..
            } = paragraph;
            let mut example_paragraph = Paragraph::new(inline_runs)
                .with_style_id("example")
                .with_footnote_refs(footnote_refs);
            if let Some(id) = id {
                example_paragraph = example_paragraph.with_id(id);
            }
            body.push(Node::Paragraph(example_paragraph));
        }
        if body.is_empty() {
            return Vec::new();
        }
        let mut example = Example::new(body).with_label(label);
        if let Some(id) = self.element_id(elem) {
            example = example.with_id(id);
        }
        vec![Node::Example(example)]
    }

    fn element_name_text(&self, label_elem: usize) -> Option<String> {
        let name_class = self.adapter.selector_str("element_name")?;
        let span_name = self.adapter.selector_str("span")?;
        self.descendants(label_elem)
            .into_iter()
            .find(|&node| {
                self.name(node) == span_name && self.attr(node, "class") == Some(name_class)
            })
            .map(|node| ruby_strip(&self.text_of(Some(node))))
    }

    // ---- bibliography ----

    fn tab_replacement(&self, element_name: &str) -> String {
        self.adapter
            .rules_object("tab_replacements")
            .and_then(|map| map.get(element_name))
            .filter(|value| !is_falsy(value))
            .map(scalar_to_string)
            .unwrap_or_else(|| "\t".to_string())
    }

    fn convert_bibitem(&self, bi: usize) -> Vec<Node> {
        let tag = self.find_first(Some(bi), self.selector("biblio_tag"));
        let mut tag_text = None;
        let mut leading_runs: Vec<InlineRun> = Vec::new();
        if let Some(tag_id) = tag {
            let tag_runs = self.collect_inline_runs(tag_id, "bibitem", None, false);
            let replacement = self.tab_replacement(self.name(tag_id));
            let mut marker_prefix = String::new();
            for run in &tag_runs {
                if let Some((before, _)) = run.text.split_once('\t') {
                    marker_prefix.push_str(before);
                    break;
                }
                marker_prefix.push_str(&run.text);
            }
            let trimmed_prefix = marker_prefix.trim();
            let bracket_marker = tag_runs.iter().any(|run| run.text.contains('\t'))
                && trimmed_prefix.starts_with('[')
                && trimmed_prefix.ends_with(']');
            if bracket_marker {
                // Bracketed bibliographic tags follow the `[n]\tOIML ...`
                // shape: the part before the tab is the marker label and the
                // part after it is the beginning of the reference body.
                // Splitting here keeps the marker column tight instead of
                // wrapping the whole tag into the hanging indent.
                let mut marker_runs = Vec::new();
                let mut body_runs = Vec::new();
                let mut after_tab = false;
                for run in tag_runs {
                    if after_tab {
                        body_runs.push(run);
                        continue;
                    }
                    if let Some(position) = run.text.find('\t') {
                        after_tab = true;
                        let (before, rest) = run.text.split_at(position);
                        let rest = rest.strip_prefix('\t').unwrap_or(rest);
                        if !before.is_empty() {
                            marker_runs.push(
                                InlineRun::new(before.to_string())
                                    .with_style_id(run.style_id.clone()),
                            );
                        }
                        if !rest.is_empty() {
                            body_runs.push(
                                InlineRun::new(rest.to_string())
                                    .with_style_id(run.style_id.clone()),
                            );
                        }
                    } else {
                        marker_runs.push(run);
                    }
                }
                let joined: String = marker_runs.iter().map(|run| run.text.as_str()).collect();
                tag_text = Some(ruby_strip(&joined));
                leading_runs = body_runs;
            } else {
                let mut tag_runs = tag_runs;
                for run in &mut tag_runs {
                    if run.text == "\t" {
                        *run =
                            InlineRun::new(replacement.clone()).with_style_id(run.style_id.clone());
                    }
                }
                let joined: String = tag_runs.iter().map(|run| run.text.as_str()).collect();
                tag_text = Some(ruby_strip(&joined));
            }
        }
        let ref_paragraph = self
            .find_first(Some(bi), self.selector("biblio_formattedref"))
            .and_then(|formattedref| {
                let mut runs = leading_runs;
                runs.extend(self.collect_inline_runs(formattedref, "inline", None, false));
                if runs.is_empty() {
                    None
                } else {
                    Some(Paragraph::new(runs).with_style_id("bibitem"))
                }
            });
        if tag_text.is_none() && ref_paragraph.is_none() {
            return Vec::new();
        }
        let mut item = BibliographyItem::default();
        if let Some(tag_text) = tag_text {
            item = item.with_tag(tag_text);
        }
        if let Some(ref_paragraph) = ref_paragraph {
            item = item.with_formattedref(ref_paragraph);
        }
        if let Some(id) = self.element_id(bi) {
            item = item.with_id(id);
        }
        vec![Node::BibliographyItem(item)]
    }

    // ---- lists ----

    fn list_mapping_kinds(&self) -> BTreeMap<String, Option<String>> {
        let mut kinds = BTreeMap::new();
        if let Some(mapping) = self.adapter.rules_object("element_mapping") {
            for (name, entry) in mapping {
                let Some(entry) = entry.as_object() else {
                    continue;
                };
                if entry.get("content_type").and_then(Value::as_str) == Some("list") {
                    let kind = entry
                        .get("kind")
                        .filter(|value| !is_falsy(value))
                        .map(scalar_to_string);
                    kinds.insert(name.clone(), kind);
                }
            }
        }
        kinds
    }

    fn convert_list(&self, elem: usize, kind: &str) -> List {
        if self.name(elem) == "dl" {
            return self.convert_definition_list(elem);
        }
        let mut items = Vec::new();
        let item_name = self.adapter.selector_str("list_item").map(str::to_string);
        let label_name = self
            .adapter
            .selector_str("list_item_label")
            .map(str::to_string);
        let para_name = self.adapter.selector_str("paragraph").map(str::to_string);
        let list_mapping = self.list_mapping_kinds();
        for li in self.each_child(elem, item_name.as_deref()) {
            let marker = if kind != "bullet" {
                let label_elem = self.find_first(Some(li), label_name.as_deref().unwrap_or(""));
                label_elem.map(|id| self.text_of(Some(id)))
            } else {
                None
            };
            let mut content = Vec::new();
            for child in self.direct_children(li) {
                let child_name = self.name(child).to_string();
                if para_name.as_deref() == Some(child_name.as_str()) {
                    content.push(Node::Paragraph(self.convert_paragraph(child)));
                } else if let Some(nested_kind) = list_mapping.get(&child_name) {
                    let nested_kind = nested_kind.clone().unwrap_or_else(|| "bullet".to_string());
                    content.push(Node::List(self.convert_list(child, &nested_kind)));
                }
            }
            if content.is_empty() {
                let runs = self.collect_inline_runs(li, "inline", None, false);
                content.push(Node::Paragraph(Paragraph::new(runs)));
            }
            let mut item = ListItem::new(content);
            if let Some(marker) = marker {
                item = item.with_marker(marker);
            }
            items.push(item);
        }
        let style_id = if kind == "ordered" {
            "list_ordered"
        } else {
            "list_bullet"
        };
        List::new(items)
            .with_kind(kind.to_string())
            .with_style_id(style_id)
    }

    fn convert_definition_list(&self, elem: usize) -> List {
        let mut items = Vec::new();
        let para_name = self.adapter.selector_str("paragraph").map(str::to_string);
        let mut current_marker: Option<String> = None;
        for child in self.direct_children(elem) {
            let child_name = self.name(child).to_string();
            if child_name == "dt" {
                current_marker = Some(ruby_strip(&self.text_of(Some(child))));
            } else if child_name == "dd" {
                let mut content = Vec::new();
                for nested in self.direct_children(child) {
                    if para_name.as_deref() == Some(self.name(nested))
                        && self.parent(nested) == Some(child)
                    {
                        content.push(Node::Paragraph(self.convert_paragraph(nested)));
                    }
                }
                if content.is_empty() {
                    let runs = self.collect_inline_runs(child, "inline", None, false);
                    content.push(Node::Paragraph(Paragraph::new(runs)));
                }
                let mut item = ListItem::new(content);
                if let Some(marker) = current_marker.take() {
                    item = item.with_marker(marker);
                }
                items.push(item);
                current_marker = None;
            }
        }
        List::new(items)
            .with_kind("definition")
            .with_style_id("list_bullet")
    }

    // ---- tables ----

    fn convert_table(&self, elem: usize) -> Table {
        let header_elem = self.find_first(Some(elem), self.selector("table_header"));
        let (header, header_footnotes) = self.convert_table_rows(header_elem, true);
        let body_elem = self.find_first(Some(elem), self.selector("table_body"));
        let (body, body_footnotes) = self.convert_table_rows(body_elem, false);
        let caption = self.extract_table_caption(elem);
        let mut footnotes = header_footnotes;
        footnotes.extend(body_footnotes);
        let mut table = Table::new(header, body).with_style_id("table");
        if let Some(id) = self.element_id(elem) {
            table = table.with_id(id);
        }
        if let Some(caption) = caption {
            table = table.with_caption(caption);
        }
        table.with_footnotes(footnotes)
    }

    fn extract_table_caption(&self, elem: usize) -> Option<Paragraph> {
        let name = self
            .find_first(Some(elem), self.selector("figure_caption"))
            .or_else(|| self.find_first(Some(elem), self.selector("figure_caption_fallback")))?;
        let runs = self.collect_inline_runs(name, "inline", None, false);
        if runs.is_empty() {
            None
        } else {
            Some(Paragraph::new(runs).with_style_id("figure_caption"))
        }
    }

    fn convert_table_rows(
        &self,
        parent: Option<usize>,
        is_header: bool,
    ) -> (Vec<TableRow>, Vec<Footnote>) {
        let Some(parent) = parent else {
            return (Vec::new(), Vec::new());
        };
        let mut rows = Vec::new();
        let mut footnotes = Vec::new();
        let row_name = self.adapter.selector_str("table_row").map(str::to_string);
        let cell_names: Vec<String> = self
            .adapter
            .selector_names("table_cell")
            .into_iter()
            .map(str::to_string)
            .collect();
        for tr in self.each_child(parent, row_name.as_deref()) {
            let mut cells = Vec::new();
            for cell in self.direct_children(tr) {
                if !cell_names.iter().any(|name| name == self.name(cell)) {
                    continue;
                }
                let (runs, cell_footnotes) = self.cell_runs_with_footnotes(cell);
                footnotes.extend(cell_footnotes);
                let style_id = if is_header {
                    "table_header_cell"
                } else {
                    "table_cell"
                };
                let colspan = self
                    .attr(cell, "colspan")
                    .map(crate::style::ruby_to_i)
                    .unwrap_or(1);
                let rowspan = self
                    .attr(cell, "rowspan")
                    .map(crate::style::ruby_to_i)
                    .unwrap_or(1);
                let mut cell_model = TableCell::new(vec![Node::Paragraph(
                    Paragraph::new(runs).with_style_id(style_id),
                )])
                .with_colspan(u32_clamp(colspan))
                .with_rowspan(u32_clamp(rowspan))
                .with_style_id(style_id);
                if let Some(align) = self.attr(cell, "align") {
                    cell_model = cell_model.with_align(align);
                }
                if let Some(valign) = self.attr(cell, "valign") {
                    cell_model = cell_model.with_valign(valign);
                }
                cells.push(cell_model);
            }
            rows.push(TableRow::new(cells));
        }
        (rows, footnotes)
    }

    fn cell_runs_with_footnotes(&self, cell: usize) -> (Vec<InlineRun>, Vec<Footnote>) {
        let fn_name = self
            .adapter
            .selector_str("footnote_marker")
            .map(str::to_string);
        let mut runs = self.collect_inline_runs(cell, "inline", fn_name.as_deref(), false);
        let Some(fn_name) = fn_name else {
            return (runs, Vec::new());
        };
        let mut footnotes = Vec::new();
        for node in self.descendants(cell) {
            if self.name(node) != fn_name {
                continue;
            }
            let marker = self
                .attr(node, "reference")
                .map(str::to_string)
                .or_else(|| self.attr(node, "id").map(str::to_string))
                .unwrap_or_default();
            if !marker.is_empty() {
                runs.push(
                    InlineRun::new(marker.clone())
                        .with_style_id("inline")
                        .with_baseline_shift(BaselineShift::Sup)
                        .with_font_size_scale(0.7),
                );
            }
            footnotes.push(self.table_footnote(node, marker));
        }
        (runs, footnotes)
    }

    fn table_footnote(&self, fn_elem: usize, marker: String) -> Footnote {
        let mut body = Vec::new();
        if let Some(para_name) = self.adapter.selector_str("paragraph") {
            for child in self.direct_children(fn_elem) {
                if self.name(child) == para_name {
                    body.push(Node::Paragraph(self.convert_paragraph(child)));
                }
            }
        }
        let mut footnote = Footnote::new(marker, body);
        if let Some(id) = self.element_id(fn_elem) {
            footnote = footnote.with_id(id);
        }
        footnote
    }

    // ---- inline run collection ----

    fn collect_inline_runs(
        &self,
        elem: usize,
        default_style: &str,
        exclude: Option<&str>,
        footnote_markers: bool,
    ) -> Vec<InlineRun> {
        let mut walker = InlineWalker::new(self, exclude, footnote_markers);
        walker.walk_children(elem, default_style, BaselineShift::Normal, 1.0, false);
        walker.runs
    }
}

// ---------------------------------------------------------------------------
// Inline run collection
// ---------------------------------------------------------------------------

enum OwnedChild {
    Element(usize),
    Text(String),
}

struct InlineWalker<'c, 'a> {
    conv: &'c Conversion<'a>,
    stem_name: Option<String>,
    fn_name: Option<String>,
    stem_formatted_name: Option<String>,
    math_name: Option<String>,
    math_text_name: Option<String>,
    tab_name: Option<String>,
    br_name: Option<String>,
    link_name: Option<String>,
    formatted_link_name: Option<String>,
    link_target_attribute: Option<String>,
    xref_name: Option<String>,
    skip_metadata: Vec<String>,
    block_level: Vec<String>,
    inline_styles: Map<String, Value>,
    exclude: Option<String>,
    runs: Vec<InlineRun>,
}

impl<'c, 'a> InlineWalker<'c, 'a> {
    fn new(conv: &'c Conversion<'a>, exclude: Option<&str>, footnote_markers: bool) -> Self {
        let adapter = conv.adapter;
        Self {
            conv,
            stem_name: adapter.selector_str("stem").map(str::to_string),
            fn_name: if footnote_markers {
                adapter.selector_str("footnote_marker").map(str::to_string)
            } else {
                None
            },
            stem_formatted_name: adapter.selector_str("stem_formatted").map(str::to_string),
            math_name: adapter.selector_str("math").map(str::to_string),
            math_text_name: adapter.selector_str("math_text").map(str::to_string),
            tab_name: adapter.selector_str("tab_inline").map(str::to_string),
            br_name: adapter.selector_str("break_inline").map(str::to_string),
            link_name: adapter.selector_str("link_element").map(str::to_string),
            formatted_link_name: adapter
                .selector_str("link_formatted_element")
                .map(str::to_string),
            link_target_attribute: adapter
                .selector_str("link_target_attribute")
                .map(str::to_string),
            xref_name: if adapter.selector_present("biblio_formattedref") {
                Some("fmt-xref".to_string())
            } else {
                None
            },
            skip_metadata: adapter.rules_string_list("skip_metadata_elements"),
            block_level: adapter.rules_string_list("block_level_elements"),
            inline_styles: adapter
                .rules_object("inline_styles")
                .cloned()
                .unwrap_or_default(),
            exclude: exclude.map(str::to_string),
            runs: Vec::new(),
        }
    }

    fn walk_children(
        &mut self,
        elem: usize,
        style: &str,
        baseline: BaselineShift,
        scale: f64,
        in_xref: bool,
    ) {
        let children: Vec<OwnedChild> = self.conv.tree.nodes[elem]
            .children
            .iter()
            .map(|child| match child {
                XmlChild::Text(text) => OwnedChild::Text(text.clone()),
                XmlChild::Element(id) => OwnedChild::Element(*id),
            })
            .collect();
        for child in children {
            match child {
                OwnedChild::Text(text) => {
                    let raw = normalize_text(&text);
                    if raw.is_empty() {
                        continue;
                    }
                    let text = if in_xref {
                        format_locality_text(&raw)
                    } else {
                        raw
                    };
                    self.runs.push(
                        InlineRun::new(text)
                            .with_style_id(style)
                            .with_baseline_shift(baseline)
                            .with_font_size_scale(scale),
                    );
                }
                OwnedChild::Element(id) => self.walk_element(id, style, baseline, scale, in_xref),
            }
        }
    }

    fn walk_element(
        &mut self,
        id: usize,
        style: &str,
        baseline: BaselineShift,
        scale: f64,
        in_xref: bool,
    ) {
        let node_name = self.conv.name(id).to_string();
        if self.exclude.as_deref() == Some(node_name.as_str()) {
            return;
        }
        if self.fn_name.as_deref() == Some(node_name.as_str()) {
            let marker = self
                .conv
                .attr(id, "reference")
                .or_else(|| self.conv.attr(id, "id"))
                .map(str::to_string);
            if let Some(marker) = marker {
                if !marker.is_empty() {
                    self.runs.push(
                        InlineRun::new(marker)
                            .with_style_id(style)
                            .with_baseline_shift(BaselineShift::Sup)
                            .with_font_size_scale(0.7),
                    );
                }
            }
            return;
        }

        let new_style = self.resolve_inline_style(id, &node_name, style);
        let (sub_baseline, sub_scale) = self.baseline_for_style(&node_name, baseline, scale);
        let child_in_xref = in_xref || self.xref_name.as_deref() == Some(node_name.as_str());

        if self.tab_name.as_deref() == Some(node_name.as_str()) {
            self.runs.push(InlineRun::new("\t").with_style_id(style));
            return;
        }
        if self.br_name.as_deref() == Some(node_name.as_str()) {
            self.runs.push(InlineRun::new("\n").with_style_id(style));
            return;
        }
        let is_link = self.link_name.as_deref() == Some(node_name.as_str());
        let is_formatted_link = self.formatted_link_name.as_deref() == Some(node_name.as_str());
        if is_link && self.conv.formatted_copy_sibling(id, &node_name) {
            // The presentation XML mirrors the plain link as a following
            // formatted `semx` copy; only the formatted copy is rendered.
            return;
        }
        if is_link || is_formatted_link {
            let has_content = !self.conv.visible_text_excluding(id, &[]).is_empty();
            if !has_content {
                if let Some(target) = self
                    .link_target_attribute
                    .as_deref()
                    .and_then(|attr| self.conv.attr(id, attr))
                {
                    let text = link_fallback_text(target);
                    if !text.is_empty() {
                        self.runs.push(InlineRun::new(text).with_style_id(style));
                    }
                    return;
                }
            }
        }
        if self.stem_name.as_deref() == Some(node_name.as_str()) {
            if !self
                .conv
                .sibling_exists(self.conv.parent(id), self.stem_formatted_name.as_deref())
            {
                self.walk_stem(id, style);
            }
            return;
        }
        if self.stem_formatted_name.as_deref() == Some(node_name.as_str()) {
            self.walk_math(id, style);
            return;
        }
        if self.skip_metadata.iter().any(|name| name == &node_name) {
            return;
        }
        if self.block_level.iter().any(|name| name == &node_name) {
            return;
        }
        self.walk_children(id, &new_style, sub_baseline, sub_scale, child_in_xref);
    }

    fn resolve_inline_style(&self, elem: usize, node_name: &str, current: &str) -> String {
        if let Some(mapped) = self.inline_styles.get(node_name) {
            if !is_falsy(mapped) {
                return scalar_to_string(mapped);
            }
        }
        if self.conv.adapter.selector_str("span") == Some(node_name) {
            if let Some(span_styles) = self.conv.adapter.rules_object("span_class_styles") {
                if let Some(class) = self.conv.attr(elem, "class") {
                    if let Some(mapped) = span_styles.get(class) {
                        if !is_falsy(mapped) {
                            return scalar_to_string(mapped);
                        }
                    }
                }
            }
        }
        current.to_string()
    }

    fn baseline_for_style(
        &self,
        node_name: &str,
        baseline: BaselineShift,
        scale: f64,
    ) -> (BaselineShift, f64) {
        let Some(mapping) = self.inline_styles.get(node_name) else {
            return (baseline, scale);
        };
        if is_falsy(mapping) {
            return (baseline, scale);
        }
        match scalar_to_string(mapping).as_str() {
            "subscript" => (BaselineShift::Sub, round_four_decimals(scale * 0.7)),
            "superscript" => (BaselineShift::Sup, round_four_decimals(scale * 0.7)),
            _ => (baseline, scale),
        }
    }

    fn walk_stem(&mut self, stem_elem: usize, style: &str) {
        if self.emit_math_text(stem_elem, style) {
            return;
        }
        let formatted = self.stem_formatted_name.clone().unwrap_or_default();
        let math = self.math_name.clone().unwrap_or_default();
        let target = self
            .conv
            .find_first(Some(stem_elem), &formatted)
            .or_else(|| self.conv.find_first(Some(stem_elem), &math));
        if let Some(target) = target {
            self.walk_math(target, style);
        }
    }

    /// Emits the configured plain-text representation of a stem when the
    /// flavor names a `math_text` selector (for example the `<asciimath>`
    /// markup paired with the MathML). Returns `true` when text was emitted.
    ///
    /// Some presentation stems keep their visible text beside the math
    /// markup (a `<semx>` wrapping `50 000<asciimath>50000</asciimath>`);
    /// that visible text wins over the markup fallback.
    fn emit_math_text(&mut self, elem: usize, style: &str) -> bool {
        let Some(name) = self.math_text_name.clone() else {
            return false;
        };
        let visible = self.conv.visible_text_excluding(
            elem,
            &[self.math_name.as_deref().unwrap_or(""), name.as_str()],
        );
        if !visible.is_empty() {
            self.runs.push(InlineRun::new(visible).with_style_id(style));
            return true;
        }
        let found = if self.conv.name(elem) == name {
            Some(elem)
        } else {
            self.conv
                .descendants(elem)
                .into_iter()
                .find(|&id| self.conv.name(id) == name)
        };
        let Some(target) = found else {
            return false;
        };
        let raw = self.conv.text_of(Some(target));
        let compact = self
            .conv
            .adapter
            .rules_dig(&["math_text_compact"])
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let text = if compact {
            compact_math_text(&raw)
        } else {
            raw
        };
        if text.is_empty() {
            return false;
        }
        self.runs.push(InlineRun::new(text).with_style_id(style));
        true
    }

    fn walk_math(&mut self, elem: usize, style: &str) {
        if self.emit_math_text(elem, style) {
            return;
        }
        let math_name = self.math_name.clone();
        let math_elem = if math_name.as_deref() == Some(self.conv.name(elem)) {
            Some(elem)
        } else {
            let name = math_name.as_deref();
            self.conv
                .descendants(elem)
                .into_iter()
                .find(|&id| Some(self.conv.name(id)) == name)
        };
        let Some(math_elem) = math_elem else {
            return;
        };
        let math_xml = self.conv.serialize_element(math_elem);
        let extracted = crate::math_ml::extract_from_xml(&math_xml, style);
        for run in extracted {
            let baseline = match run.baseline_shift {
                crate::math_ml::BaselineShift::Normal => BaselineShift::Normal,
                crate::math_ml::BaselineShift::Sub => BaselineShift::Sub,
                crate::math_ml::BaselineShift::Sup => BaselineShift::Sup,
            };
            let mut output = InlineRun::new(run.text)
                .with_style_id(run.style_id)
                .with_baseline_shift(baseline)
                .with_font_size_scale(run.font_size_scale);
            if let Some(href) = run.href {
                output = output.with_href(href);
            }
            self.runs.push(output);
        }
    }
}

// ---------------------------------------------------------------------------
// Text helpers
// ---------------------------------------------------------------------------

fn is_falsy(value: &Value) -> bool {
    value.is_null() || matches!(value, Value::Bool(false))
}

/// Compacts AsciiMath display text without altering its alphanumeric token set
/// (quotes and operators separate tokens, so their spacing is redundant).
fn compact_math_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if text[index..].starts_with("_(\"") {
            if let Some(close) = text[index + 3..].find("\")").map(|rel| index + 3 + rel) {
                let inner = &text[index + 3..close];
                if !inner.is_empty() && !inner.contains(char::is_whitespace) {
                    out.push('_');
                    out.push_str(inner);
                    index = close + 2;
                    continue;
                }
            }
        }
        if text[index..].starts_with("<=") {
            out.push('≤');
            index += 2;
            continue;
        }
        if text[index..].starts_with(">=") {
            out.push('≥');
            index += 2;
            continue;
        }
        let ch = text[index..].chars().next().unwrap_or_default();
        if ch != '"' {
            out.push(ch);
        }
        index += ch.len_utf8();
    }
    let chars: Vec<char> = out.chars().collect();
    let mut compact = String::with_capacity(out.len());
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_whitespace() {
            let previous = chars[..index]
                .iter()
                .rev()
                .find(|candidate| !candidate.is_whitespace());
            let next = chars[index + 1..]
                .iter()
                .find(|candidate| !candidate.is_whitespace());
            let keep = matches!((previous, next), (Some(previous), Some(next))
                if previous.is_ascii_alphanumeric() && next.is_ascii_alphanumeric());
            if keep {
                compact.push(' ');
            }
        } else {
            compact.push(*ch);
        }
    }
    compact
}

fn scalar_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn value_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => scalar_to_string(other),
    }
}

fn string_or_default(map: Option<&Map<String, Value>>, key: &str, default: &str) -> String {
    match map.and_then(|map| map.get(key)) {
        Some(value) if !is_falsy(value) => scalar_to_string(value),
        _ => default.to_string(),
    }
}

fn mapping_kind(entry: &Map<String, Value>) -> String {
    match entry.get("kind") {
        Some(value) if !is_falsy(value) => scalar_to_string(value),
        _ => "bullet".to_string(),
    }
}

fn id_seen(ids: &[String], id: &Option<String>) -> bool {
    id.as_ref().is_some_and(|id| ids.contains(id))
}

fn u32_clamp(value: i64) -> u32 {
    value.clamp(0, i64::from(u32::MAX)) as u32
}

fn derive_metadata_fields(result: &mut Metadata) {
    let lang = result.get("language").map(value_string).unwrap_or_default();
    let version_date = result.get("revision_date").map(value_string);
    let year = version_date
        .as_ref()
        .map(|date| date.chars().take(4).collect::<String>());
    let is_year = |value: &str| value.len() == 4 && value.bytes().all(|byte| byte.is_ascii_digit());

    if let Some(year) = year.as_ref() {
        if is_year(year) {
            result.insert("revision_year".to_string(), Value::String(year.clone()));
        }
    }
    if lang.is_empty() && version_date.is_none() {
        return;
    }
    let lang_initial = lang
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().collect::<String>())
        .unwrap_or_default();
    let year_part = match year.as_ref() {
        Some(year) if is_year(year) => format!("{year} "),
        _ => String::new(),
    };
    result.insert(
        "edition_label".to_string(),
        Value::String(format!("{year_part}({lang_initial})")),
    );
}

fn round_four_decimals(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

fn is_ruby_whitespace(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{000b}' | '\u{000c}')
}

/// Ruby `String#strip`: trims NUL and ASCII whitespace only.
fn ruby_strip(text: &str) -> String {
    text.trim_matches(|ch| ch == '\0' || is_ruby_whitespace(ch))
        .to_string()
}

fn is_unicode_space(ch: char) -> bool {
    matches!(
        ch,
        '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200b}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// Ruby `split(sep)` semantics: no trailing empty fields, empty input yields
/// an empty list.
fn ruby_split(text: &str, separator: char) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut parts: Vec<&str> = text.split(separator).collect();
    while matches!(parts.last(), Some(part) if part.is_empty()) {
        parts.pop();
    }
    parts
}

/// Ruby `split(/\s+/)`: leading empty field kept when the string starts with
/// whitespace, trailing empties dropped.
fn split_regex_whitespace(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if is_ruby_whitespace(char::from(bytes[index])) {
            parts.push(&text[start..index]);
            while index < bytes.len() && is_ruby_whitespace(char::from(bytes[index])) {
                index += 1;
            }
            start = index;
        } else {
            index += 1;
        }
    }
    parts.push(&text[start..]);
    while matches!(parts.last(), Some(part) if part.is_empty()) {
        parts.pop();
    }
    parts
}

fn parse_segment(segment: &str) -> (Option<&str>, Vec<(String, String)>) {
    let name = match segment.find('[') {
        Some(0) => None,
        Some(index) => Some(&segment[..index]),
        None => Some(segment),
    };
    (name, parse_predicates(segment))
}

/// Parses every `[@attr='value']` predicate group in `segment`; all groups
/// must match (`title[@type='main'][@language='fr']`).
fn parse_predicates(segment: &str) -> Vec<(String, String)> {
    let mut predicates = Vec::new();
    let mut rest = segment;
    while let Some(start) = rest.find("[@") {
        let after = &rest[start..];
        let Some(end) = after.find(']') else {
            break;
        };
        if let Some(predicate) = parse_predicate_group(&after[2..end]) {
            predicates.push(predicate);
        }
        rest = &after[end + 1..];
    }
    predicates
}

fn parse_predicate_group(inside: &str) -> Option<(String, String)> {
    let (attr, value_part) = inside.split_once('=')?;
    if attr.is_empty() {
        return None;
    }
    let quote = value_part.chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let rest = &value_part[quote.len_utf8()..];
    let value = rest.strip_suffix(quote)?;
    if value.is_empty() || value.contains('\'') || value.contains('"') {
        return None;
    }
    Some((attr.trim().to_string(), value.to_string()))
}

/// Fallback text for an empty link element: the target with a
/// `mailto:` scheme stripped, matching the FO link template.
fn link_fallback_text(target: &str) -> String {
    let trimmed = target.trim();
    trimmed
        .strip_prefix("mailto:")
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

/// Ruby `normalize_text`: Unicode spaces become ASCII spaces; newline-bearing
/// text keeps one space at each boundary and collapses internal whitespace
/// runs.
fn normalize_text(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| if is_unicode_space(ch) { ' ' } else { ch })
        .collect();
    if !cleaned.contains('\n') {
        return cleaned;
    }
    let stripped = ruby_strip(&cleaned);
    if stripped.is_empty() {
        if cleaned.chars().any(is_ruby_whitespace) {
            return " ".to_string();
        }
        return String::new();
    }
    let lead = if cleaned.chars().next().is_some_and(is_ruby_whitespace) {
        " "
    } else {
        ""
    };
    let trail = if cleaned.chars().last().is_some_and(is_ruby_whitespace) {
        " "
    } else {
        ""
    };
    format!("{lead}{}{trail}", collapse_ruby_whitespace(&stripped))
}

fn collapse_ruby_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_whitespace = false;
    for ch in text.chars() {
        if is_ruby_whitespace(ch) {
            if !in_whitespace {
                out.push(' ');
                in_whitespace = true;
            }
        } else {
            out.push(ch);
            in_whitespace = false;
        }
    }
    out
}

/// Ruby `format_locality_text`: `clause=5.1.1` -> `clause 5.1.1`.
fn format_locality_text(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index].is_ascii_alphabetic() {
            let start = index;
            while index < chars.len() && chars[index].is_ascii_alphabetic() {
                index += 1;
            }
            for &ch in &chars[start..index] {
                out.push(ch);
            }
            if index < chars.len() && chars[index] == '=' {
                out.push(' ');
                index += 1;
            }
        } else {
            out.push(chars[index]);
            index += 1;
        }
    }
    out
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}
