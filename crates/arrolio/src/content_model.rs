//! Runtime Content model mirroring Ruby `Arrolio::Content::*`.
//!
//! This is the presentation-adjacent runtime tree (style ids, inline runs,
//! sections with heterogeneous children, document metadata/preface/cover/
//! bibliography, annotations) used by the generic XML adapter and the
//! generic flow builder.
//!
//! It is distinct from the v0 schema-driven [`crate::content`] module
//! (`Content`, `Block`, ...): that module models the serialized semantic
//! document contract with serde, while this module mirrors the Ruby
//! runtime classes 1:1 and does not derive serde.
//!
//! Ruby symbols (style ids, list kinds, form-field types, ...) are
//! represented as plain `String` values: `:body` becomes `"body"`,
//! `:heading_1` becomes `"heading_1"`.
//!
//! Nested Ruby classes map to prefixed Rust types:
//! `Content::Table::Row` -> [`TableRow`], `Content::Table::Cell` ->
//! [`TableCell`], `Content::List::Item` -> [`ListItem`].

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::error::{ModelError, Result};

/// Document metadata hash (Ruby `metadata.to_h`, symbol/string keys become
/// plain string keys).
pub type Metadata = BTreeMap<String, Value>;

/// Vertical baseline shift of a content inline run (Ruby
/// `Content::InlineRun::BASELINE_NORMAL` = `nil`, `BASELINE_SUB` = `:sub`,
/// `BASELINE_SUP` = `:sup`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BaselineShift {
    /// Normal baseline (Ruby `BASELINE_NORMAL`).
    #[default]
    Normal,
    /// Subscript baseline (Ruby `BASELINE_SUB`).
    Sub,
    /// Superscript baseline (Ruby `BASELINE_SUP`).
    Sup,
}

/// Heterogeneous content child tree node.
///
/// Ruby content containers hold untyped arrays of nodes (`children: [...]`,
/// `body: [...]`, `content: [...]`). The Rust tree uses this enum so every
/// container can hold any node kind. Ruby's bare strings inside cell/body
/// arrays map to [`Node::Text`].
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Section(Section),
    Paragraph(Paragraph),
    InlineRun(InlineRun),
    Heading(Heading),
    Hyperlink(Hyperlink),
    Formula(Formula),
    Preformatted(Preformatted),
    PageBreak(PageBreak),
    Footnote(Footnote),
    IndexEntry(IndexEntry),
    FormField(FormField),
    Table(Table),
    List(List),
    Image(Image),
    Note(Note),
    Example(Example),
    TermEntry(TermEntry),
    FigureGroup(FigureGroup),
    BibliographyItem(BibliographyItem),
    Annotation(Annotation),
    /// A bare string value (Ruby wraps plain strings in `Array(...)`, e.g.
    /// table-cell content passed as `"h1"`).
    Text(String),
}

impl Node {
    /// Plain-text projection used by `body_text` and cell text joins.
    ///
    /// Ruby maps a `Paragraph` to `#text` and anything else through `#to_s`
    /// (an object inspect). The Rust model returns the deterministic textual
    /// payload where one exists (paragraph text, bare text, heading title,
    /// preformatted lines, formula fallback) and the empty string otherwise.
    pub fn text(&self) -> String {
        match self {
            Node::Paragraph(paragraph) => paragraph.text(),
            Node::Text(text) => text.clone(),
            Node::Heading(heading) => heading.title.clone(),
            Node::Preformatted(preformatted) => preformatted.text(),
            Node::Formula(formula) => formula.text_fallback.clone(),
            _ => String::new(),
        }
    }

    /// Ruby `empty?` where the node class defines one; nodes without an
    /// emptiness predicate are never empty.
    pub fn is_empty(&self) -> bool {
        match self {
            Node::Paragraph(paragraph) => paragraph.is_empty(),
            Node::Text(text) => text.is_empty(),
            Node::Preformatted(preformatted) => preformatted.is_empty(),
            Node::Footnote(footnote) => footnote.is_empty(),
            Node::Note(note) => note.is_empty(),
            Node::Example(example) => example.is_empty(),
            Node::TermEntry(entry) => entry.is_empty(),
            Node::FigureGroup(group) => group.is_empty(),
            Node::BibliographyItem(item) => item.is_empty(),
            _ => false,
        }
    }

    /// Ruby class basename, used in validation error messages.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Node::Section(_) => "Section",
            Node::Paragraph(_) => "Paragraph",
            Node::InlineRun(_) => "InlineRun",
            Node::Heading(_) => "Heading",
            Node::Hyperlink(_) => "Hyperlink",
            Node::Formula(_) => "Formula",
            Node::Preformatted(_) => "Preformatted",
            Node::PageBreak(_) => "PageBreak",
            Node::Footnote(_) => "Footnote",
            Node::IndexEntry(_) => "IndexEntry",
            Node::FormField(_) => "FormField",
            Node::Table(_) => "Table",
            Node::List(_) => "List",
            Node::Image(_) => "Image",
            Node::Note(_) => "Note",
            Node::Example(_) => "Example",
            Node::TermEntry(_) => "TermEntry",
            Node::FigureGroup(_) => "FigureGroup",
            Node::BibliographyItem(_) => "BibliographyItem",
            Node::Annotation(_) => "Annotation",
            Node::Text(_) => "Text",
        }
    }
}

macro_rules! node_from {
    ($($variant:ident => $ty:ty),* $(,)?) => {
        $(
            impl From<$ty> for Node {
                fn from(value: $ty) -> Self {
                    Node::$variant(value)
                }
            }
        )*
    };
}

node_from! {
    Section => Section,
    Paragraph => Paragraph,
    InlineRun => InlineRun,
    Heading => Heading,
    Hyperlink => Hyperlink,
    Formula => Formula,
    Preformatted => Preformatted,
    PageBreak => PageBreak,
    Footnote => Footnote,
    IndexEntry => IndexEntry,
    FormField => FormField,
    Table => Table,
    List => List,
    Image => Image,
    Note => Note,
    Example => Example,
    TermEntry => TermEntry,
    FigureGroup => FigureGroup,
    BibliographyItem => BibliographyItem,
    Annotation => Annotation,
}

impl From<String> for Node {
    fn from(value: String) -> Self {
        Node::Text(value)
    }
}

impl From<&str> for Node {
    fn from(value: &str) -> Self {
        Node::Text(value.to_string())
    }
}

/// A single inline run within a paragraph (Ruby `Content::InlineRun`).
#[derive(Debug, Clone, PartialEq)]
pub struct InlineRun {
    pub text: String,
    /// Style id symbol as a string (default `"inline"`).
    pub style_id: String,
    pub href: Option<String>,
    pub baseline_shift: BaselineShift,
    pub font_size_scale: f64,
}

impl Default for InlineRun {
    fn default() -> Self {
        Self {
            text: String::new(),
            style_id: "inline".to_string(),
            href: None,
            baseline_shift: BaselineShift::Normal,
            font_size_scale: 1.0,
        }
    }
}

impl InlineRun {
    /// Creates an inline run with Ruby defaults (`style_id: :inline`, no
    /// href, normal baseline, scale `1.0`).
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Creates an inline run with an explicit `style_id`.
    pub fn styled(text: impl Into<String>, style_id: impl Into<String>) -> Self {
        Self::new(text).with_style_id(style_id)
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_href(mut self, href: impl Into<String>) -> Self {
        self.href = Some(href.into());
        self
    }

    pub fn with_baseline_shift(mut self, baseline_shift: BaselineShift) -> Self {
        self.baseline_shift = baseline_shift;
        self
    }

    pub fn with_font_size_scale(mut self, font_size_scale: f64) -> Self {
        self.font_size_scale = font_size_scale;
        self
    }

    /// Ruby `subscript?`.
    pub fn subscript(&self) -> bool {
        self.baseline_shift == BaselineShift::Sub
    }

    /// Ruby `superscript?`.
    pub fn superscript(&self) -> bool {
        self.baseline_shift == BaselineShift::Sup
    }
}

/// A paragraph of inline runs (Ruby `Content::Paragraph`).
#[derive(Debug, Clone, PartialEq)]
pub struct Paragraph {
    pub inline_runs: Vec<InlineRun>,
    /// Style id symbol as a string (default `"body"`).
    pub style_id: String,
    pub id: Option<String>,
    pub footnote_refs: Vec<String>,
}

impl Default for Paragraph {
    fn default() -> Self {
        Self {
            inline_runs: Vec::new(),
            style_id: "body".to_string(),
            id: None,
            footnote_refs: Vec::new(),
        }
    }
}

impl Paragraph {
    pub fn new(inline_runs: Vec<InlineRun>) -> Self {
        Self {
            inline_runs,
            ..Self::default()
        }
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_footnote_refs(mut self, footnote_refs: Vec<String>) -> Self {
        self.footnote_refs = footnote_refs;
        self
    }

    /// Concatenated run text.
    pub fn text(&self) -> String {
        self.inline_runs
            .iter()
            .map(|run| run.text.as_str())
            .collect()
    }

    /// Ruby `empty?`: no runs or only whitespace.
    pub fn is_empty(&self) -> bool {
        self.inline_runs.is_empty() || self.text().trim().is_empty()
    }
}

/// A section node (Ruby `Content::Section`).
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// `None` represents a title-less section (Ruby `title: nil`).
    pub title: Option<String>,
    pub level: u32,
    pub number: Option<String>,
    pub id: Option<String>,
    pub children: Vec<Node>,
    /// Style id symbol as a string (default `"section_body"`).
    pub style_id: String,
    /// Title style id; defaults to `heading_<level>`.
    pub title_style_id: String,
}

impl Default for Section {
    fn default() -> Self {
        Self {
            title: None,
            level: 1,
            number: None,
            id: None,
            children: Vec::new(),
            style_id: "section_body".to_string(),
            title_style_id: "heading_1".to_string(),
        }
    }
}

impl Section {
    /// Ruby `Section.new` defaults: level 1, no title/number/id/children,
    /// `style_id: :section_body`, `title_style_id: :heading_1`.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Changes the level and keeps the auto-derived `heading_<level>`
    /// title style in sync unless it was explicitly overridden.
    pub fn with_level(mut self, level: u32) -> Self {
        let previous_default = format!("heading_{}", self.level);
        if self.title_style_id == previous_default {
            self.title_style_id = format!("heading_{level}");
        }
        self.level = level;
        self
    }

    pub fn with_number(mut self, number: impl Into<String>) -> Self {
        self.number = Some(number.into());
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_children(mut self, children: Vec<Node>) -> Self {
        self.children = children;
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_title_style_id(mut self, title_style_id: impl Into<String>) -> Self {
        self.title_style_id = title_style_id.into();
        self
    }

    /// Ruby `heading?`: a section has a title (empty string still counts).
    pub fn heading(&self) -> bool {
        self.title.is_some()
    }
}

/// A semantic heading (Ruby `Content::Heading`).
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    pub level: u32,
    pub number: Option<String>,
    pub title: String,
    pub id: Option<String>,
    /// Defaults to `"heading_1"` regardless of `level` (Ruby parity).
    pub style_id: String,
}

impl Heading {
    pub fn new(level: u32, title: impl Into<String>) -> Self {
        Self {
            level,
            number: None,
            title: title.into(),
            id: None,
            style_id: "heading_1".to_string(),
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

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    /// Ruby `inline_header?`: number present but title empty.
    pub fn inline_header(&self) -> bool {
        self.number.is_some() && self.title.is_empty()
    }
}

/// Inline runs wrapped with a hyperlink target (Ruby `Content::Hyperlink`).
#[derive(Debug, Clone, PartialEq)]
pub struct Hyperlink {
    pub runs: Vec<InlineRun>,
    pub target: String,
    pub internal_link: bool,
    pub id: Option<String>,
}

impl Hyperlink {
    /// Creates an external link (Ruby `internal: false` default).
    pub fn new(runs: Vec<InlineRun>, target: impl Into<String>) -> Self {
        Self {
            runs,
            target: target.into(),
            internal_link: false,
            id: None,
        }
    }

    pub fn with_internal(mut self, internal: bool) -> Self {
        self.internal_link = internal;
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Ruby `internal?`.
    pub fn internal(&self) -> bool {
        self.internal_link
    }

    /// Ruby `external?`.
    pub fn external(&self) -> bool {
        !self.internal()
    }
}

/// A formula: MathML root plus rendered text fallback (Ruby
/// `Content::Formula`).
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    pub mathml: String,
    pub text_fallback: String,
    /// Style id symbol as a string (default `"body"`).
    pub style_id: String,
}

impl Formula {
    pub fn new(mathml: impl Into<String>, text_fallback: impl Into<String>) -> Self {
        Self {
            mathml: mathml.into(),
            text_fallback: text_fallback.into(),
            style_id: "body".to_string(),
        }
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }
}

/// A preformatted text block (Ruby `Content::Preformatted`).
#[derive(Debug, Clone, PartialEq)]
pub struct Preformatted {
    pub lines: Vec<String>,
    pub language: Option<String>,
    /// Style id symbol as a string (default `"preformatted"`).
    pub style_id: String,
    pub id: Option<String>,
}

impl Preformatted {
    pub fn new<I, S>(lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            lines: lines.into_iter().map(Into::into).collect(),
            language: None,
            style_id: "preformatted".to_string(),
            id: None,
        }
    }

    pub fn with_language(mut self, language: impl Into<String>) -> Self {
        self.language = Some(language.into());
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Lines joined with `\n`.
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Ruby `empty?`: no lines or all lines empty.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() || self.lines.iter().all(String::is_empty)
    }
}

/// An explicit page break (Ruby `Content::PageBreak`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageBreak {
    pub id: Option<String>,
}

impl PageBreak {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// A footnote reference with marker and body (Ruby `Content::Footnote`).
#[derive(Debug, Clone, PartialEq)]
pub struct Footnote {
    pub marker: String,
    pub body: Vec<Node>,
    pub id: Option<String>,
    /// Style id symbol as a string (default `"footnote"`).
    pub style_id: String,
}

impl Footnote {
    pub fn new(marker: impl Into<String>, body: Vec<Node>) -> Self {
        Self {
            marker: marker.into(),
            body,
            id: None,
            style_id: "footnote".to_string(),
        }
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    /// Joins body child text with spaces (Ruby `body_text`).
    pub fn body_text(&self) -> String {
        self.body
            .iter()
            .map(Node::text)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Ruby `empty?`: marker and body are both empty.
    pub fn is_empty(&self) -> bool {
        self.marker.is_empty() && self.body.is_empty()
    }
}

/// A single index entry (Ruby `Content::IndexEntry`).
#[derive(Debug, Clone)]
pub struct IndexEntry {
    pub term: String,
    /// Sorted and deduplicated on construction (Ruby
    /// `Array(page_numbers).map(&:to_i).sort.uniq`).
    pub page_numbers: Vec<i64>,
    pub see_also: Vec<String>,
    pub style_id: String,
}

impl IndexEntry {
    pub fn new<I>(term: impl Into<String>, page_numbers: I) -> Self
    where
        I: IntoIterator<Item = i64>,
    {
        let sorted: BTreeSet<i64> = page_numbers.into_iter().collect();
        Self {
            term: term.into(),
            page_numbers: sorted.into_iter().collect(),
            see_also: Vec::new(),
            style_id: "index_entry".to_string(),
        }
    }

    pub fn with_see_also<I, S>(mut self, see_also: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.see_also = see_also.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    /// Returns a new entry with `number` appended when not already present
    /// (Ruby `add_page`; appends without re-sorting).
    pub fn add_page(&self, number: i64) -> Self {
        if self.page_numbers.contains(&number) {
            return self.clone();
        }
        let mut updated = self.clone();
        updated.page_numbers.push(number);
        updated
    }

    /// Uppercased first character of the term, or `""` (Ruby
    /// `first_letter`).
    pub fn first_letter(&self) -> String {
        self.term
            .chars()
            .next()
            .map(|character| character.to_uppercase().collect::<String>())
            .unwrap_or_default()
    }

    /// Comma-separated page numbers (Ruby `page_numbers_str`).
    pub fn page_numbers_str(&self) -> String {
        self.page_numbers
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Ruby `IndexEntry#==` compares term, page numbers and see-also; the
/// style id is not part of equality.
impl PartialEq for IndexEntry {
    fn eq(&self, other: &Self) -> bool {
        self.term == other.term
            && self.page_numbers == other.page_numbers
            && self.see_also == other.see_also
    }
}

/// A form field for interactive PDF AcroForms (Ruby `Content::FormField`).
#[derive(Debug, Clone)]
pub struct FormField {
    /// Ruby `type` (`:text`, `:checkbox`, `:radio`, `:signature`); symbol
    /// stored as a string.
    pub field_type: String,
    pub name: String,
    pub value: Option<Value>,
    pub page_number: i64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Style id symbol as a string (default `"form_field"`).
    pub style_id: String,
}

impl FormField {
    /// Ruby `FormField::TYPES` (symbols as strings).
    pub const TYPES: [&'static str; 4] = ["text", "checkbox", "radio", "signature"];

    pub fn new(
        field_type: impl Into<String>,
        name: impl Into<String>,
        page_number: i64,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> Self {
        Self {
            field_type: field_type.into(),
            name: name.into(),
            value: None,
            page_number,
            x,
            y,
            width,
            height,
            style_id: "form_field".to_string(),
        }
    }

    pub fn with_value(mut self, value: Value) -> Self {
        self.value = Some(value);
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    /// Ruby `text?`.
    pub fn is_text(&self) -> bool {
        self.field_type == "text"
    }

    /// Ruby `checkbox?`.
    pub fn is_checkbox(&self) -> bool {
        self.field_type == "checkbox"
    }

    /// Ruby `radio?`.
    pub fn is_radio(&self) -> bool {
        self.field_type == "radio"
    }
}

/// Ruby `FormField#==` compares type, name, value, page number and
/// geometry; the style id is not part of equality.
impl PartialEq for FormField {
    fn eq(&self, other: &Self) -> bool {
        self.field_type == other.field_type
            && self.name == other.name
            && self.value == other.value
            && self.page_number == other.page_number
            && self.x == other.x
            && self.y == other.y
            && self.width == other.width
            && self.height == other.height
    }
}

/// A table cell (Ruby `Content::Table::Cell`).
#[derive(Debug, Clone, PartialEq)]
pub struct TableCell {
    pub content: Vec<Node>,
    pub colspan: u32,
    pub rowspan: u32,
    /// Style id symbol as a string (default `"table_cell"`).
    pub style_id: String,
    pub align: Option<String>,
    pub valign: Option<String>,
}

impl TableCell {
    pub fn new(content: Vec<Node>) -> Self {
        Self {
            content,
            colspan: 1,
            rowspan: 1,
            style_id: "table_cell".to_string(),
            align: None,
            valign: None,
        }
    }

    /// Coerces a plain string into a one-element [`Node::Text`] cell (Ruby
    /// `Cell.new("a")`).
    pub fn from_text(text: impl Into<String>) -> Self {
        Self::new(vec![Node::Text(text.into())])
    }

    pub fn with_colspan(mut self, colspan: u32) -> Self {
        self.colspan = colspan;
        self
    }

    pub fn with_rowspan(mut self, rowspan: u32) -> Self {
        self.rowspan = rowspan;
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_align(mut self, align: impl Into<String>) -> Self {
        self.align = Some(align.into());
        self
    }

    pub fn with_valign(mut self, valign: impl Into<String>) -> Self {
        self.valign = Some(valign.into());
        self
    }

    /// Joins content child text with spaces (Ruby `text`).
    pub fn text(&self) -> String {
        self.content
            .iter()
            .map(Node::text)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A table row (Ruby `Content::Table::Row`).
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    pub cells: Vec<TableCell>,
    pub min_height: f64,
}

impl TableRow {
    pub fn new(cells: Vec<TableCell>) -> Self {
        Self {
            cells,
            min_height: 0.0,
        }
    }

    /// Coerces plain strings into cells (Ruby `Table.new(header: [['h1',
    /// 'h2']])` array coercion).
    pub fn from_texts<I, S>(texts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::new(texts.into_iter().map(TableCell::from_text).collect())
    }

    pub fn with_min_height(mut self, min_height: f64) -> Self {
        self.min_height = min_height;
        self
    }

    /// Ruby `length`.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, TableCell> {
        self.cells.iter()
    }
}

impl<'a> IntoIterator for &'a TableRow {
    type Item = &'a TableCell;
    type IntoIter = std::slice::Iter<'a, TableCell>;

    fn into_iter(self) -> Self::IntoIter {
        self.cells.iter()
    }
}

impl<'a> IntoIterator for &'a Table {
    type Item = &'a TableRow;
    type IntoIter =
        std::iter::Chain<std::slice::Iter<'a, TableRow>, std::slice::Iter<'a, TableRow>>;

    fn into_iter(self) -> Self::IntoIter {
        self.header.iter().chain(self.body.iter())
    }
}

/// A table with header and body rows (Ruby `Content::Table`).
#[derive(Debug, Clone)]
pub struct Table {
    pub header: Vec<TableRow>,
    pub body: Vec<TableRow>,
    pub column_widths: Option<Vec<f64>>,
    /// Style id symbol as a string (default `"table"`).
    pub style_id: String,
    pub id: Option<String>,
    pub caption: Option<Paragraph>,
    pub footnotes: Vec<Footnote>,
}

impl Table {
    pub fn new(header: Vec<TableRow>, body: Vec<TableRow>) -> Self {
        Self {
            header,
            body,
            column_widths: None,
            style_id: "table".to_string(),
            id: None,
            caption: None,
            footnotes: Vec::new(),
        }
    }

    pub fn with_column_widths(mut self, column_widths: Vec<f64>) -> Self {
        self.column_widths = Some(column_widths);
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_caption(mut self, caption: Paragraph) -> Self {
        self.caption = Some(caption);
        self
    }

    pub fn with_footnotes(mut self, footnotes: Vec<Footnote>) -> Self {
        self.footnotes = footnotes;
        self
    }

    /// Header rows followed by body rows (Ruby `rows`).
    pub fn rows(&self) -> Vec<&TableRow> {
        self.header.iter().chain(self.body.iter()).collect()
    }

    /// Colspan-aware column count (Ruby `column_count`).
    pub fn column_count(&self) -> u32 {
        self.rows()
            .iter()
            .map(|row| row.cells.iter().map(|cell| cell.colspan).sum::<u32>())
            .max()
            .unwrap_or(0)
    }
}

/// Ruby `Table#==` compares header, body, column widths, style id, id and
/// footnotes; the caption is not part of equality.
impl PartialEq for Table {
    fn eq(&self, other: &Self) -> bool {
        self.header == other.header
            && self.body == other.body
            && self.column_widths == other.column_widths
            && self.style_id == other.style_id
            && self.id == other.id
            && self.footnotes == other.footnotes
    }
}

/// A single item within a list (Ruby `Content::List::Item`).
#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    pub content: Vec<Node>,
    pub marker: Option<String>,
}

impl ListItem {
    pub fn new(content: Vec<Node>) -> Self {
        Self {
            content,
            marker: None,
        }
    }

    /// Wraps a single node as item content (Ruby `Array(content)`).
    pub fn from_node(node: impl Into<Node>) -> Self {
        Self::new(vec![node.into()])
    }

    pub fn with_marker(mut self, marker: impl Into<String>) -> Self {
        self.marker = Some(marker.into());
        self
    }

    /// Joins content child text with spaces (Ruby `text`).
    pub fn text(&self) -> String {
        self.content
            .iter()
            .map(Node::text)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A bullet/ordered/definition list (Ruby `Content::List`).
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    pub items: Vec<ListItem>,
    /// List kind symbol as a string (default `"bullet"`).
    pub kind: String,
    /// Style id symbol as a string (default `"list"`).
    pub style_id: String,
    pub id: Option<String>,
}

impl List {
    pub fn new(items: Vec<ListItem>) -> Self {
        Self {
            items,
            kind: "bullet".to_string(),
            style_id: "list".to_string(),
            id: None,
        }
    }

    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = kind.into();
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Ruby `ordered?`.
    pub fn ordered(&self) -> bool {
        self.kind == "ordered"
    }

    /// Ruby `bullet?`.
    pub fn bullet(&self) -> bool {
        self.kind == "bullet"
    }
}

/// An image reference (Ruby `Content::Image`).
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub src: String,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub alt: Option<String>,
    /// Style id symbol as a string (default `"figure_image"`).
    pub style_id: String,
    pub id: Option<String>,
}

impl Image {
    pub fn new(src: impl Into<String>) -> Self {
        Self {
            src: src.into(),
            width: None,
            height: None,
            alt: None,
            style_id: "figure_image".to_string(),
            id: None,
        }
    }

    pub fn with_width(mut self, width: f64) -> Self {
        self.width = Some(width);
        self
    }

    pub fn with_height(mut self, height: f64) -> Self {
        self.height = Some(height);
        self
    }

    pub fn with_alt(mut self, alt: impl Into<String>) -> Self {
        self.alt = Some(alt.into());
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// A semantic note group (Ruby `Content::Note`).
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub label: String,
    pub body: Vec<Node>,
    pub id: Option<String>,
    /// Style id symbol as a string (default `"note"`).
    pub style_id: String,
}

impl Note {
    pub fn new(body: Vec<Node>) -> Self {
        Self {
            label: String::new(),
            body,
            id: None,
            style_id: "note".to_string(),
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    /// Joins body child text with spaces (Ruby `body_text`).
    pub fn body_text(&self) -> String {
        self.body
            .iter()
            .map(Node::text)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Ruby `empty?`: empty body or all children are empty paragraphs.
    pub fn is_empty(&self) -> bool {
        self.body.is_empty()
            || self
                .body
                .iter()
                .all(|node| matches!(node, Node::Paragraph(paragraph) if paragraph.is_empty()))
    }
}

/// A semantic example group (Ruby `Content::Example`).
#[derive(Debug, Clone, PartialEq)]
pub struct Example {
    pub label: String,
    pub body: Vec<Node>,
    pub id: Option<String>,
    /// Style id symbol as a string (default `"example"`).
    pub style_id: String,
}

impl Example {
    pub fn new(body: Vec<Node>) -> Self {
        Self {
            label: String::new(),
            body,
            id: None,
            style_id: "example".to_string(),
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    /// Joins body child text with spaces (Ruby `body_text`).
    pub fn body_text(&self) -> String {
        self.body
            .iter()
            .map(Node::text)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Ruby `empty?`: empty body or all children are empty paragraphs.
    pub fn is_empty(&self) -> bool {
        self.body.is_empty()
            || self
                .body
                .iter()
                .all(|node| matches!(node, Node::Paragraph(paragraph) if paragraph.is_empty()))
    }
}

/// A dictionary term entry (Ruby `Content::TermEntry`).
#[derive(Debug, Clone, PartialEq)]
pub struct TermEntry {
    pub number: Option<String>,
    /// String or Paragraph in Ruby; represented as a boxed [`Node`].
    pub preferred: Option<Box<Node>>,
    pub definition: Vec<Node>,
    /// String or Paragraph in Ruby; represented as a boxed [`Node`].
    pub source: Option<Box<Node>>,
    pub id: Option<String>,
    /// Style id symbol as a string (default `"term"`).
    pub style_id: String,
}

impl Default for TermEntry {
    fn default() -> Self {
        Self {
            number: None,
            preferred: None,
            definition: Vec::new(),
            source: None,
            id: None,
            style_id: "term".to_string(),
        }
    }
}

impl TermEntry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_number(mut self, number: impl Into<String>) -> Self {
        self.number = Some(number.into());
        self
    }

    pub fn with_preferred(mut self, preferred: impl Into<Node>) -> Self {
        self.preferred = Some(Box::new(preferred.into()));
        self
    }

    pub fn with_definition(mut self, definition: Vec<Node>) -> Self {
        self.definition = definition;
        self
    }

    pub fn with_source(mut self, source: impl Into<Node>) -> Self {
        self.source = Some(Box::new(source.into()));
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    /// Ruby `empty?`: no preferred term, no definition and no number
    /// (source is not considered).
    pub fn is_empty(&self) -> bool {
        self.preferred.is_none() && self.definition.is_empty() && self.number.is_none()
    }
}

/// A figure group: optional image plus optional caption paragraph (Ruby
/// `Content::FigureGroup`).
#[derive(Debug, Clone, PartialEq)]
pub struct FigureGroup {
    pub image: Option<Image>,
    pub caption: Option<Paragraph>,
    pub id: Option<String>,
    /// Style id symbol as a string (default `"figure"`).
    pub style_id: String,
}

impl Default for FigureGroup {
    fn default() -> Self {
        Self {
            image: None,
            caption: None,
            id: None,
            style_id: "figure".to_string(),
        }
    }
}

impl FigureGroup {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_image(mut self, image: Image) -> Self {
        self.image = Some(image);
        self
    }

    pub fn with_caption(mut self, caption: Paragraph) -> Self {
        self.caption = Some(caption);
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    /// Ruby `empty?`: no image and no caption (or an empty caption).
    pub fn is_empty(&self) -> bool {
        self.image.is_none()
            && self
                .caption
                .as_ref()
                .is_none_or(|caption| caption.is_empty())
    }
}

/// A single bibliography entry (Ruby `Content::BibliographyItem`).
#[derive(Debug, Clone, PartialEq)]
pub struct BibliographyItem {
    pub tag: Option<String>,
    pub formattedref: Option<Paragraph>,
    pub id: Option<String>,
    /// Style id symbol as a string (default `"bibitem"`).
    pub style_id: String,
}

impl Default for BibliographyItem {
    fn default() -> Self {
        Self {
            tag: None,
            formattedref: None,
            id: None,
            style_id: "bibitem".to_string(),
        }
    }
}

impl BibliographyItem {
    pub fn new(formattedref: Paragraph) -> Self {
        Self {
            formattedref: Some(formattedref),
            ..Self::default()
        }
    }

    pub fn with_formattedref(mut self, formattedref: Paragraph) -> Self {
        self.formattedref = Some(formattedref);
        self
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    /// Formatted reference text; empty when no formatted reference exists.
    pub fn text(&self) -> String {
        self.formattedref
            .as_ref()
            .map(Paragraph::text)
            .unwrap_or_default()
    }

    /// Ruby `empty?`: no tag and no formatted reference (or an empty
    /// formatted reference paragraph).
    pub fn is_empty(&self) -> bool {
        self.tag.is_none()
            && self
                .formattedref
                .as_ref()
                .is_none_or(|paragraph| paragraph.is_empty())
    }
}

/// Annotation target: Ruby accepts a String or a Hash (symbol or string
/// keys). JSON values carry both without losing fidelity: a non-empty
/// string or a non-empty object.
#[derive(Debug, Clone, PartialEq)]
pub enum AnnotationTarget {
    Text(String),
    Map(serde_json::Map<String, Value>),
}

impl AnnotationTarget {
    pub fn from_value(value: Value) -> Result<Self> {
        match value {
            Value::String(text) => {
                if text.is_empty() {
                    Err(ModelError::Validation(
                        "Annotation target string is empty".to_string(),
                    ))
                } else {
                    Ok(Self::Text(text))
                }
            }
            Value::Object(map) => {
                if map.is_empty() {
                    Err(ModelError::Validation(
                        "Annotation target hash is empty".to_string(),
                    ))
                } else {
                    Ok(Self::Map(map))
                }
            }
            other => Err(ModelError::Validation(format!(
                "Annotation target must be a String or Hash; got {}",
                json_type_name(&other)
            ))),
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Self::Text(text) => Value::String(text.clone()),
            Self::Map(map) => Value::Object(map.clone()),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::Map(map) => map.is_empty(),
        }
    }
}

impl TryFrom<Value> for AnnotationTarget {
    type Error = ModelError;

    fn try_from(value: Value) -> Result<Self> {
        Self::from_value(value)
    }
}

impl From<&str> for AnnotationTarget {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<String> for AnnotationTarget {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<serde_json::Map<String, Value>> for AnnotationTarget {
    fn from(value: serde_json::Map<String, Value>) -> Self {
        Self::Map(value)
    }
}

fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "hash",
    }
}

/// An annotation over a content target (Ruby `Content::Annotation`).
///
/// The open `target`, `headword`, `payload`, and `value` shapes are kept as
/// JSON values (Ruby accepts arbitrary objects); unknown kinds round-trip
/// unchanged. This differs deliberately from the schema-side
/// [`crate::content::Annotation`], whose `Target` is a closed tagged enum
/// for the eight CHAM target syntaxes and whose `params` are string-only.
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    pub id: String,
    pub target: AnnotationTarget,
    pub kind: String,
    pub params: BTreeMap<String, Value>,
    pub headword: Option<Value>,
    pub payload: Option<Value>,
    pub value: Option<Value>,
    pub layer: Option<String>,
    pub order: Option<i64>,
    pub display_order: Option<i64>,
    pub contributor: Option<String>,
}

impl Annotation {
    /// Validates the required fields (Ruby raises `ContentError` when id,
    /// target or kind is missing/empty).
    pub fn new(
        id: impl Into<String>,
        target: AnnotationTarget,
        kind: impl Into<String>,
    ) -> Result<Self> {
        let id = id.into();
        if id.is_empty() {
            return Err(ModelError::Validation(
                "Annotation id is required".to_string(),
            ));
        }
        if target.is_empty() {
            return Err(ModelError::Validation(match &target {
                AnnotationTarget::Text(_) => "Annotation target string is empty".to_string(),
                AnnotationTarget::Map(_) => "Annotation target hash is empty".to_string(),
            }));
        }
        let kind = kind.into();
        if kind.is_empty() {
            return Err(ModelError::Validation(
                "Annotation kind is required".to_string(),
            ));
        }
        Ok(Self {
            id,
            target,
            kind,
            params: BTreeMap::new(),
            headword: None,
            payload: None,
            value: None,
            layer: None,
            order: None,
            display_order: None,
            contributor: None,
        })
    }

    pub fn with_params(mut self, params: BTreeMap<String, Value>) -> Self {
        self.params = params;
        self
    }

    pub fn with_param(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }

    pub fn with_headword(mut self, headword: impl Into<Value>) -> Self {
        self.headword = Some(headword.into());
        self
    }

    pub fn with_payload(mut self, payload: impl Into<Value>) -> Self {
        self.payload = Some(payload.into());
        self
    }

    pub fn with_value(mut self, value: impl Into<Value>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn with_layer(mut self, layer: impl Into<String>) -> Self {
        self.layer = Some(layer.into());
        self
    }

    pub fn with_order(mut self, order: i64) -> Self {
        self.order = Some(order);
        self
    }

    pub fn with_display_order(mut self, display_order: i64) -> Self {
        self.display_order = Some(display_order);
        self
    }

    pub fn with_contributor(mut self, contributor: impl Into<String>) -> Self {
        self.contributor = Some(contributor.into());
        self
    }
}

/// The document root (Ruby `Content::Document`).
#[derive(Debug, Clone)]
pub struct Document {
    pub metadata: Metadata,
    pub sections: Vec<Section>,
    pub preface: Vec<Section>,
    pub bibliography: Vec<Section>,
    /// Ruby cover hash (`extract_cover`), or `None`.
    pub cover: Option<Metadata>,
    /// Style id symbol as a string (default `"document"`).
    pub style_id: String,
    pub footnotes: Vec<Footnote>,
    pub title_block: Option<Paragraph>,
    pub annotations: Vec<Annotation>,
    /// Annotation layers reuse the schema-side
    /// [`crate::content::AnnotationLayer`].
    pub annotation_layers: Vec<crate::content::AnnotationLayer>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            metadata: Metadata::new(),
            sections: Vec::new(),
            preface: Vec::new(),
            bibliography: Vec::new(),
            cover: None,
            style_id: "document".to_string(),
            footnotes: Vec::new(),
            title_block: None,
            annotations: Vec::new(),
            annotation_layers: Vec::new(),
        }
    }
}

impl Document {
    /// Creates a document from metadata and body sections with Ruby
    /// defaults for every other field.
    pub fn new(metadata: Metadata, sections: Vec<Section>) -> Self {
        Self {
            metadata,
            sections,
            ..Self::default()
        }
    }

    /// Ruby `Document.build(metadata:, &block)` / `Builder.build`.
    pub fn build(metadata: Metadata, build: impl FnOnce(&mut Builder)) -> Self {
        Builder::build(metadata, build)
    }

    /// Dynamic-node constructor matching Ruby `Document#initialize` runtime
    /// validation: every entry in `sections`/`preface`/`bibliography` must
    /// be [`Node::Section`] and every entry in `annotations` must be
    /// [`Node::Annotation`].
    pub fn from_nodes(parts: DocumentNodes) -> Result<Self> {
        Ok(Self {
            metadata: parts.metadata,
            sections: validate_sections(parts.sections, "sections")?,
            preface: validate_sections(parts.preface, "preface")?,
            bibliography: validate_sections(parts.bibliography, "bibliography")?,
            cover: parts.cover,
            style_id: parts.style_id.unwrap_or_else(|| "document".to_string()),
            footnotes: parts.footnotes,
            title_block: parts.title_block,
            annotations: validate_annotations(parts.annotations)?,
            annotation_layers: parts.annotation_layers,
        })
    }

    pub fn with_preface(mut self, preface: Vec<Section>) -> Self {
        self.preface = preface;
        self
    }

    pub fn with_bibliography(mut self, bibliography: Vec<Section>) -> Self {
        self.bibliography = bibliography;
        self
    }

    pub fn with_cover(mut self, cover: Metadata) -> Self {
        self.cover = Some(cover);
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_footnotes(mut self, footnotes: Vec<Footnote>) -> Self {
        self.footnotes = footnotes;
        self
    }

    pub fn with_title_block(mut self, title_block: Paragraph) -> Self {
        self.title_block = Some(title_block);
        self
    }

    pub fn with_annotations(mut self, annotations: Vec<Annotation>) -> Self {
        self.annotations = annotations;
        self
    }

    pub fn with_annotation_layers(
        mut self,
        annotation_layers: Vec<crate::content::AnnotationLayer>,
    ) -> Self {
        self.annotation_layers = annotation_layers;
        self
    }

    /// Ruby `title` (`metadata[:title] || metadata['title']`; Rust
    /// metadata keys are plain strings).
    pub fn title(&self) -> Option<&Value> {
        self.metadata_value("title")
    }

    /// Ruby `docidentifier`.
    pub fn docidentifier(&self) -> Option<&Value> {
        self.metadata_value("docidentifier")
    }

    /// Ruby `edition`.
    pub fn edition(&self) -> Option<&Value> {
        self.metadata_value("edition")
    }

    fn metadata_value(&self, key: &str) -> Option<&Value> {
        self.metadata.get(key).filter(|value| !value.is_null())
    }

    /// Converts this runtime document into the v0 schema
    /// [`crate::content::Content`].
    ///
    /// Delegates to [`crate::content_bridge::to_content`], which documents
    /// the full mapping.
    pub fn to_content(&self) -> Result<crate::content::Content> {
        crate::content_bridge::to_content(self)
    }
}

/// Ruby `Document#==` compares metadata, sections, preface, bibliography,
/// cover, style id, footnotes, annotations and annotation layers; the
/// title block is not part of equality.
impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        self.metadata == other.metadata
            && self.sections == other.sections
            && self.preface == other.preface
            && self.bibliography == other.bibliography
            && self.cover == other.cover
            && self.style_id == other.style_id
            && self.footnotes == other.footnotes
            && self.annotations == other.annotations
            && self.annotation_layers == other.annotation_layers
    }
}

/// Dynamic-node input for [`Document::from_nodes`].
#[derive(Debug, Clone, Default)]
pub struct DocumentNodes {
    pub metadata: Metadata,
    pub sections: Vec<Node>,
    pub preface: Vec<Node>,
    pub bibliography: Vec<Node>,
    pub cover: Option<Metadata>,
    pub style_id: Option<String>,
    pub footnotes: Vec<Footnote>,
    pub title_block: Option<Paragraph>,
    pub annotations: Vec<Node>,
    pub annotation_layers: Vec<crate::content::AnnotationLayer>,
}

impl DocumentNodes {
    pub fn new() -> Self {
        Self::default()
    }
}

fn validate_sections(nodes: Vec<Node>, field: &str) -> Result<Vec<Section>> {
    nodes
        .into_iter()
        .map(|node| match node {
            Node::Section(section) => Ok(section),
            other => Err(ModelError::Validation(format!(
                "{field} must contain only Content::Section instances; got {}",
                other.kind_name()
            ))),
        })
        .collect()
}

fn validate_annotations(nodes: Vec<Node>) -> Result<Vec<Annotation>> {
    nodes
        .into_iter()
        .map(|node| match node {
            Node::Annotation(annotation) => Ok(annotation),
            other => Err(ModelError::Validation(format!(
                "annotations must contain only Content::Annotation instances; got {}",
                other.kind_name()
            ))),
        })
        .collect()
}

/// Fluent document builder (Ruby `Content::Builder`).
#[derive(Debug, Clone, Default)]
pub struct Builder {
    pub metadata: Metadata,
    pub sections: Vec<Section>,
}

impl Builder {
    pub fn new(metadata: Metadata) -> Self {
        Self {
            metadata,
            sections: Vec::new(),
        }
    }

    /// Ruby `Builder.build(metadata:, &block)`.
    pub fn build(metadata: Metadata, build: impl FnOnce(&mut Builder)) -> Document {
        let mut builder = Self::new(metadata);
        build(&mut builder);
        builder.to_document()
    }

    /// Appends a section. Block receives the section builder; returns `self`
    /// for chaining.
    pub fn section(
        &mut self,
        options: SectionOptions,
        build: impl FnOnce(&mut SectionBuilder),
    ) -> &mut Self {
        let level = options.level.unwrap_or(1);
        let style_id = options
            .style_id
            .unwrap_or_else(|| "section_body".to_string());
        let mut section = SectionBuilder {
            title: options.title,
            level,
            number: options.number,
            id: options.id,
            style_id,
            title_style_id: options.title_style_id,
            children: Vec::new(),
        };
        build(&mut section);
        self.sections.push(section.build());
        self
    }

    /// Produces the document (Ruby `to_document`).
    pub fn to_document(&self) -> Document {
        Document::new(self.metadata.clone(), self.sections.clone())
    }
}

/// Options for [`Builder::section`] / [`SectionBuilder::section`].
///
/// `None` means "context default": top-level sections default to level 1
/// and style id `"section_body"`; nested sections default to the parent
/// level plus one and the parent's style id (Ruby
/// `opts[:level] ||= @level + 1`, `opts.fetch(:style_id, @style_id)`).
#[derive(Debug, Clone, Default)]
pub struct SectionOptions {
    pub title: Option<String>,
    pub number: Option<String>,
    pub level: Option<u32>,
    pub id: Option<String>,
    pub style_id: Option<String>,
    pub title_style_id: Option<String>,
}

impl SectionOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_number(mut self, number: impl Into<String>) -> Self {
        self.number = Some(number.into());
        self
    }

    pub fn with_level(mut self, level: u32) -> Self {
        self.level = Some(level);
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = Some(style_id.into());
        self
    }

    pub fn with_title_style_id(mut self, title_style_id: impl Into<String>) -> Self {
        self.title_style_id = Some(title_style_id.into());
        self
    }
}

/// Options for [`SectionBuilder::paragraph_with`] and
/// [`SectionBuilder::paragraph_runs`].
#[derive(Debug, Clone)]
pub struct ParagraphOptions {
    /// Paragraph style id (default `"body"`).
    pub style_id: String,
    pub id: Option<String>,
}

impl Default for ParagraphOptions {
    fn default() -> Self {
        Self {
            style_id: "body".to_string(),
            id: None,
        }
    }
}

impl ParagraphOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// Options for [`SectionBuilder::list_with`].
#[derive(Debug, Clone)]
pub struct ListOptions {
    /// List kind symbol as a string (default `"bullet"`).
    pub kind: String,
    /// List style id (default `"list"`).
    pub style_id: String,
    pub id: Option<String>,
}

impl Default for ListOptions {
    fn default() -> Self {
        Self {
            kind: "bullet".to_string(),
            style_id: "list".to_string(),
            id: None,
        }
    }
}

impl ListOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = kind.into();
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// Options for [`SectionBuilder::table_with`].
#[derive(Debug, Clone)]
pub struct TableOptions {
    pub column_widths: Option<Vec<f64>>,
    /// Table style id (default `"table"`).
    pub style_id: String,
    pub id: Option<String>,
}

impl Default for TableOptions {
    fn default() -> Self {
        Self {
            column_widths: None,
            style_id: "table".to_string(),
            id: None,
        }
    }
}

impl TableOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_column_widths(mut self, column_widths: Vec<f64>) -> Self {
        self.column_widths = Some(column_widths);
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// Section builder produced by [`Builder::section`] (Ruby
/// `Content::SectionBuilder`).
#[derive(Debug, Clone)]
pub struct SectionBuilder {
    pub title: Option<String>,
    pub level: u32,
    pub number: Option<String>,
    pub id: Option<String>,
    pub style_id: String,
    pub title_style_id: Option<String>,
    pub children: Vec<Node>,
}

impl Default for SectionBuilder {
    fn default() -> Self {
        Self {
            title: None,
            level: 1,
            number: None,
            id: None,
            style_id: "section_body".to_string(),
            title_style_id: None,
            children: Vec::new(),
        }
    }
}

impl SectionBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ruby `paragraph(text, style_id: :body, id: nil)` without a block:
    /// a single `"inline"` run.
    pub fn paragraph(&mut self, text: impl Into<String>) -> &mut Self {
        let paragraph = Paragraph::new(vec![InlineRun::new(text)]);
        self.children.push(Node::Paragraph(paragraph));
        self
    }

    /// Ruby `paragraph(style_id:, id:) { |p| ... }`: runs come from a
    /// [`ParagraphBuilder`]; paragraph style and id from `options`.
    pub fn paragraph_with(
        &mut self,
        options: ParagraphOptions,
        build: impl FnOnce(&mut ParagraphBuilder),
    ) -> &mut Self {
        let mut paragraph_builder = ParagraphBuilder::new();
        build(&mut paragraph_builder);
        self.children.push(Node::Paragraph(paragraph_from_builder(
            paragraph_builder,
            options,
        )));
        self
    }

    /// Appends a paragraph from pre-built runs with explicit options.
    pub fn paragraph_runs(&mut self, runs: Vec<InlineRun>, options: ParagraphOptions) -> &mut Self {
        let mut paragraph = Paragraph::new(runs).with_style_id(options.style_id);
        if let Some(id) = options.id {
            paragraph = paragraph.with_id(id);
        }
        self.children.push(Node::Paragraph(paragraph));
        self
    }

    /// Ruby `list(items, kind: :bullet, style_id: :list, id: nil)`.
    pub fn list(&mut self, items: Vec<ListItem>) -> &mut Self {
        self.children.push(Node::List(List::new(items)));
        self
    }

    /// [`SectionBuilder::list`] with explicit options.
    pub fn list_with(&mut self, items: Vec<ListItem>, options: ListOptions) -> &mut Self {
        let mut list = List::new(items)
            .with_kind(options.kind)
            .with_style_id(options.style_id);
        if let Some(id) = options.id {
            list = list.with_id(id);
        }
        self.children.push(Node::List(list));
        self
    }

    /// Ruby `table(header: [], body: [], style_id: :table, id: nil)`.
    pub fn table(&mut self, header: Vec<TableRow>, body: Vec<TableRow>) -> &mut Self {
        self.children.push(Node::Table(Table::new(header, body)));
        self
    }

    /// [`SectionBuilder::table`] with explicit options.
    pub fn table_with(
        &mut self,
        header: Vec<TableRow>,
        body: Vec<TableRow>,
        options: TableOptions,
    ) -> &mut Self {
        let mut table = Table::new(header, body).with_style_id(options.style_id);
        if let Some(widths) = options.column_widths {
            table = table.with_column_widths(widths);
        }
        if let Some(id) = options.id {
            table = table.with_id(id);
        }
        self.children.push(Node::Table(table));
        self
    }

    /// Appends a nested section. Level defaults to parent level + 1 and the
    /// style id defaults to the parent's style id (Ruby `section`).
    pub fn section(
        &mut self,
        options: SectionOptions,
        build: impl FnOnce(&mut SectionBuilder),
    ) -> &mut Self {
        let level = options.level.unwrap_or(self.level + 1);
        let style_id = options.style_id.unwrap_or_else(|| self.style_id.clone());
        let mut sub = SectionBuilder {
            title: options.title,
            level,
            number: options.number,
            id: options.id,
            style_id,
            title_style_id: options.title_style_id,
            children: Vec::new(),
        };
        build(&mut sub);
        self.children.push(Node::Section(sub.build()));
        self
    }

    /// Appends an arbitrary content node.
    pub fn add_child(&mut self, node: impl Into<Node>) -> &mut Self {
        self.children.push(node.into());
        self
    }

    /// Builds the immutable section (Ruby `build`).
    pub fn build(&self) -> Section {
        let mut section = Section::new()
            .with_level(self.level)
            .with_style_id(self.style_id.clone())
            .with_children(self.children.clone());
        section.title = self.title.clone();
        section.number = self.number.clone();
        section.id = self.id.clone();
        if let Some(title_style_id) = &self.title_style_id {
            section.title_style_id = title_style_id.clone();
        }
        section
    }
}

fn paragraph_from_builder(builder: ParagraphBuilder, options: ParagraphOptions) -> Paragraph {
    let mut paragraph = Paragraph::new(builder.into_runs()).with_style_id(options.style_id);
    if let Some(id) = options.id {
        paragraph = paragraph.with_id(id);
    }
    paragraph
}

/// Inline-run builder used by [`SectionBuilder::paragraph_with`] (Ruby
/// `Content::ParagraphBuilder`).
#[derive(Debug, Clone, Default)]
pub struct ParagraphBuilder {
    runs: Vec<InlineRun>,
}

impl ParagraphBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ruby `text(str, style_id: :inline)`.
    pub fn text(&mut self, text: impl Into<String>) -> &mut Self {
        self.runs.push(InlineRun::new(text));
        self
    }

    /// Ruby `text(str, style_id:)` with an explicit style id.
    pub fn text_with_style(
        &mut self,
        text: impl Into<String>,
        style_id: impl Into<String>,
    ) -> &mut Self {
        self.runs.push(InlineRun::styled(text, style_id));
        self
    }

    /// Ruby `strong(str)` (`style_id: :strong`).
    pub fn strong(&mut self, text: impl Into<String>) -> &mut Self {
        self.runs.push(InlineRun::styled(text, "strong"));
        self
    }

    /// Ruby `em(str)` (`style_id: :em`).
    pub fn em(&mut self, text: impl Into<String>) -> &mut Self {
        self.runs.push(InlineRun::styled(text, "em"));
        self
    }

    /// Ruby `link(str, href)` (`style_id: :link`).
    pub fn link(&mut self, text: impl Into<String>, href: impl Into<String>) -> &mut Self {
        self.runs
            .push(InlineRun::styled(text, "link").with_href(href));
        self
    }

    /// Appends a pre-built inline run.
    pub fn run(&mut self, run: InlineRun) -> &mut Self {
        self.runs.push(run);
        self
    }

    pub fn runs(&self) -> &[InlineRun] {
        &self.runs
    }

    pub fn into_runs(self) -> Vec<InlineRun> {
        self.runs
    }
}

/// Converts a runtime [`Document`] into the v0 schema
/// [`crate::content::Content`].
///
/// Delegates to [`crate::content_bridge::to_content`].
pub fn to_content(document: &Document) -> Result<crate::content::Content> {
    crate::content_bridge::to_content(document)
}
