//! Bridge from the Ruby-parity runtime content model to the v0 schema
//! [`crate::content::Content`] model.
//!
//! The generic XML adapter produces a [`crate::content_model::Document`] — the
//! presentation-adjacent runtime tree used by the flow builder and PDF
//! renderer. The reflowable HTML/EPUB renderers and the JSON schema contract
//! consume [`crate::content::Content`]. This module maps one to the other
//! deterministically, deriving stable schema-valid ids where the runtime
//! model has none.
//!
//! # Mapping
//!
//! * Document metadata → [`content::Meta`](crate::content::Meta): `id` (from
//!   `id` or `docidentifier`), `title` (`title` or `title_main`), `lang`
//!   (`lang` or `language`), `direction`, `genre`, `contributors`; all other
//!   metadata keys ride in `meta.extra`.
//! * `preface`, `sections`, `bibliography` → top-level
//!   [`Block::Section`] blocks in that order
//!   (the optional `title_block` becomes the leading `Block::Para`).
//!   `level` comes from `Section.level`; `label` and `index` are derived from
//!   `Section.number` when present (`index` is the trailing numeric part of a
//!   dotted number); `level_name` is left unset because the runtime model
//!   does not carry a hierarchy schema.
//! * [`Paragraph`] → `Block::Para`.
//!   `InlineRun` mapping: plain text styles (`inline`, `body`, empty) become
//!   `Inline::Text`; any other style id becomes
//!   `Inline::Span { role: style_id }`; a run with `href` becomes
//!   `Inline::Link`; sub/superscript baseline shifts become
//!   `Span { role: "sub" | "sup" }` (without duplicating the `subscript` /
//!   `superscript` styles). A superscript run that matches a paragraph
//!   footnote reference is emitted as `Inline::NoteRef` in place; remaining
//!   `footnote_refs` append `NoteRef`s at the end of the paragraph.
//! * `List` → `Block::List` (ordered when `kind == "ordered"`); a list item's
//!   `marker` is emitted as a leading paragraph block.
//! * `Table` → `Block::Table` (`header_rows` from the header row count,
//!   `colspan`/`rowspan` carried when greater than one). The runtime table
//!   caption (no schema field) is emitted as a preceding `Block::Para`, and
//!   table footnotes as trailing `Block::Note`s.
//! * `Note` / `Example` → `Block::Note` / `Block::Example`; a non-empty
//!   `label` is emitted as a leading paragraph block.
//! * `TermEntry` → `Block::Definition` (`term` from `preferred` with an
//!   optional `term_number` span, `definition` blocks; `source` becomes a
//!   trailing block).
//! * `FigureGroup` / `Image` → `Block::Figure` (`inline-svg:` sources become
//!   `FigureContent::Drawing`); a caption-only figure group becomes a
//!   `Block::Para`.
//! * `Formula` → `Block::Formula`; `Preformatted` → `Block::TextBlock`
//!   (the language, when set, becomes a span role `language-<lang>`);
//!   `Heading` → empty `Block::Section`; `Hyperlink` / `InlineRun` / bare
//!   `Text` → `Block::Para`.
//! * `PageBreak`, `BibliographyItem`, `IndexEntry` and `FormField` have no
//!   kernel block in v0 and become [`Block::Construct`]
//!   with roles `page_break`, `bibliography_item`, `index_entry` and
//!   `form_field` (their fields ride in `data`).
//! * Document `footnotes` become trailing `Block::Note`s. A paragraph
//!   `footnote_refs` entry is resolved against document footnotes by id or
//!   marker; unresolved references still produce a deterministic `NoteRef`.
//! * `annotations` → [`content::Annotation`](crate::content::Annotation):
//!   string targets are parsed with the CHAM target grammar (`{N}`, `@title`,
//!   `@full`, `@verse:N:C-E`, `@position:N:C-E`, `@v:N`, `[text]`, `N[text]`,
//!   plus the `@[text]`, `@N[text]` and `@verse:L` spellings); map targets are
//!   read from CHAM-style `type` objects or the runtime node/offset shape
//!   (`{node, offset_range}` → `CharRange`). Params values are stringified
//!   (nulls dropped, containers serialized as compact JSON); headword,
//!   payload and value accept string/scalar, inline-run arrays and inline
//!   JSON objects. `annotation_layers` are carried across with ids sanitized
//!   and annotation `layer` references remapped to them.
//! * Runtime `Annotation` nodes found in the block tree are collected into
//!   the output `annotations` list (they emit no block).
//!
//! Runtime `cover` and `style_id` have no v0 schema home and are skipped.
//!
//! # Ids
//!
//! Every id is deterministic and valid under the Content schema id grammar
//! (`^[A-Za-z_][A-Za-z0-9_.:-]*$`). Explicit ids are sanitized; ids that
//! cannot be sanitized, or are absent, fall back to `{prefix}-{n}` counters
//! (`sec-1`, `para-1`, `list-1`, `table-1`, `row-1`, `cell-1`, `figure-1`,
//! `formula-1`, `note-1`, `example-1`, `def-1`, `textblock-1`, `ann-1`,
//! `layer-1`). Collisions are disambiguated with a deterministic `-2`, `-3`
//! suffix. Traversal order is fixed, so the output is fully deterministic.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::cham::parse_target;
use crate::common::{Direction, ImageRef};
use crate::content::{
    Annotation as SchemaAnnotation, AnnotationLayer, Block, Construct, Content, Contributor,
    Definition, Example as SchemaExample, Figure, FigureContent, Formula as SchemaFormula, Genre,
    Headword, Inline, Link, List as SchemaList, ListItem as SchemaListItem, Meta, NodeRefTarget,
    Note as SchemaNote, NoteRef, Para, Payload, Ruby, Section as SchemaSection, Span,
    Table as SchemaTable, TableCell as SchemaTableCell, TableRow as SchemaTableRow, Target,
    TextBlock, TextInline, ValueOrInlines, Xref, XrefTarget,
};
use crate::content_model::{
    Annotation, AnnotationTarget, BaselineShift, Document, FigureGroup, Footnote, Image, InlineRun,
    List, Node, Paragraph, Preformatted, Section, Table, TableCell, TableRow, TermEntry,
};
use crate::envelope::{content_schema, schema_version};
use crate::error::{ModelError, Result};

/// Converts a runtime [`crate::content_model::Document`] into the v0 schema
/// [`crate::content::Content`] model.
///
/// The conversion is deterministic and returns typed [`ModelError`] errors
/// for malformed metadata (unknown direction/genre, malformed contributors)
/// and malformed annotations (empty id/kind, unparsable or invalid targets,
/// malformed headword/payload/value shapes).
pub fn to_content(document: &Document) -> Result<Content> {
    Converter::new(document).convert()
}

struct Converter<'a> {
    document: &'a Document,
    ids: IdAllocator,
    /// Footnote key (id or marker) → schema note id.
    footnote_ids: BTreeMap<String, String>,
    /// Footnote key → marker text, used to match superscript marker runs.
    footnote_markers: BTreeMap<String, String>,
    /// Schema note ids parallel to `Document.footnotes`.
    document_footnote_ids: Vec<String>,
    layers: Vec<AnnotationLayer>,
    /// Original annotation-layer id → converted schema layer id.
    layer_ids: BTreeMap<String, String>,
    annotations: Vec<SchemaAnnotation>,
}

impl<'a> Converter<'a> {
    fn new(document: &'a Document) -> Self {
        Self {
            document,
            ids: IdAllocator::new(),
            footnote_ids: BTreeMap::new(),
            footnote_markers: BTreeMap::new(),
            document_footnote_ids: Vec::new(),
            layers: Vec::new(),
            layer_ids: BTreeMap::new(),
            annotations: Vec::new(),
        }
    }

    fn convert(mut self) -> Result<Content> {
        let meta = convert_meta(self.document)?;
        self.convert_layers();
        self.register_document_footnotes();
        self.convert_document_annotations()?;

        let mut body: Vec<Block> = Vec::new();
        let document = self.document;
        if let Some(title_block) = &document.title_block {
            body.push(self.convert_paragraph(title_block));
        }
        body.extend(self.convert_sections(&document.preface)?);
        body.extend(self.convert_sections(&document.sections)?);
        body.extend(self.convert_sections(&document.bibliography)?);

        let footnote_ids = std::mem::take(&mut self.document_footnote_ids);
        for (footnote, note_id) in document.footnotes.iter().zip(footnote_ids) {
            let blocks = self.convert_nodes(&footnote.body)?;
            body.push(Block::Note(SchemaNote {
                id: note_id,
                blocks,
            }));
        }

        let annotations = std::mem::take(&mut self.annotations);
        let annotations = if annotations.is_empty() {
            None
        } else {
            Some(annotations)
        };
        let layers = std::mem::take(&mut self.layers);
        let annotation_layers = if layers.is_empty() {
            None
        } else {
            Some(layers)
        };

        Ok(Content {
            schema: content_schema(),
            schema_version: schema_version(),
            meta,
            body,
            annotations,
            annotation_layers,
            hierarchy: None,
            publication: None,
            resources: None,
            diagnostics: None,
        })
    }

    // ---- metadata, layers, footnotes, annotations ----

    fn convert_layers(&mut self) {
        let document = self.document;
        for layer in &document.annotation_layers {
            let id = self.ids.alloc(Some(&layer.id), "layer");
            let contributor = layer
                .contributor
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(normalize_reference_id);
            let converted = AnnotationLayer {
                id: id.clone(),
                title: layer.title.clone(),
                contributor,
                role: layer.role,
                dynasty: layer.dynasty.clone(),
                era: layer.era.clone(),
                era_year: layer.era_year.clone(),
                iso: layer.iso.clone(),
                nature: layer.nature,
            };
            let original = layer.id.trim();
            if !original.is_empty() {
                self.layer_ids
                    .entry(original.to_string())
                    .or_insert_with(|| id.clone());
            }
            self.layer_ids
                .entry(id.clone())
                .or_insert_with(|| id.clone());
            self.layers.push(converted);
        }
    }

    fn register_document_footnotes(&mut self) {
        let document = self.document;
        for footnote in &document.footnotes {
            let id = self.register_footnote(footnote);
            self.document_footnote_ids.push(id);
        }
    }

    fn register_footnote(&mut self, footnote: &Footnote) -> String {
        let id_key = footnote
            .id
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string);
        let marker_key = trimmed_non_empty(&footnote.marker).map(str::to_string);

        let existing = id_key
            .as_deref()
            .and_then(|key| self.footnote_ids.get(key))
            .or_else(|| {
                marker_key
                    .as_deref()
                    .and_then(|key| self.footnote_ids.get(key))
            })
            .cloned();
        let id = match existing {
            Some(id) => id,
            None => self.ids.alloc(footnote.id.as_deref(), "note"),
        };
        if let Some(key) = &id_key {
            self.footnote_ids.insert(key.clone(), id.clone());
        }
        if let Some(key) = &marker_key {
            self.footnote_ids
                .entry(key.clone())
                .or_insert_with(|| id.clone());
            self.footnote_markers
                .entry(key.clone())
                .or_insert_with(|| footnote.marker.trim().to_string());
        }
        if let Some(key) = &id_key {
            self.footnote_markers
                .entry(key.clone())
                .or_insert_with(|| footnote.marker.trim().to_string());
        }
        id
    }

    /// Resolves a paragraph `footnote_refs` entry to a schema note id and
    /// the matching footnote marker (when a known footnote matches).
    fn resolve_footnote_ref(&mut self, raw: &str) -> (String, Option<String>) {
        let key = raw.trim();
        if let Some(id) = self.footnote_ids.get(key) {
            return (id.clone(), self.footnote_markers.get(key).cloned());
        }
        let id = self.ids.alloc(Some(key), "note");
        self.footnote_ids.insert(key.to_string(), id.clone());
        (id, None)
    }

    fn convert_document_annotations(&mut self) -> Result<()> {
        let document = self.document;
        for annotation in &document.annotations {
            let converted = self.convert_annotation(annotation)?;
            self.annotations.push(converted);
        }
        Ok(())
    }

    fn convert_annotation(&mut self, annotation: &Annotation) -> Result<SchemaAnnotation> {
        if annotation.id.trim().is_empty() {
            return Err(ModelError::Validation(
                "annotation id is required".to_string(),
            ));
        }
        if annotation.kind.trim().is_empty() {
            return Err(ModelError::Validation(
                "annotation kind is required".to_string(),
            ));
        }
        let id = self.ids.alloc(Some(&annotation.id), "ann");
        let target = convert_annotation_target(&annotation.target)?;
        let params = convert_params(&annotation.params)?;
        let headword = annotation
            .headword
            .as_ref()
            .filter(|value| !value.is_null())
            .map(convert_headword)
            .transpose()?;
        let payload = annotation
            .payload
            .as_ref()
            .filter(|value| !value.is_null())
            .map(convert_payload)
            .transpose()?;
        let value = annotation
            .value
            .as_ref()
            .filter(|value| !value.is_null())
            .map(convert_value_or_inlines)
            .transpose()?;
        let layer = annotation
            .layer
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|raw| {
                self.layer_ids
                    .get(raw)
                    .cloned()
                    .unwrap_or_else(|| normalize_reference_id(raw))
            });
        let contributor = annotation
            .contributor
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(normalize_reference_id);
        Ok(SchemaAnnotation {
            id,
            target,
            kind: annotation.kind.clone(),
            params,
            headword,
            payload,
            value,
            layer,
            order: annotation.order,
            display_order: annotation.display_order,
            contributor,
        })
    }

    // ---- blocks ----

    fn convert_sections(&mut self, sections: &[Section]) -> Result<Vec<Block>> {
        let mut blocks = Vec::with_capacity(sections.len());
        for section in sections {
            blocks.push(self.convert_section(section)?);
        }
        Ok(blocks)
    }

    fn convert_section(&mut self, section: &Section) -> Result<Block> {
        let id = self.ids.alloc(section.id.as_deref(), "sec");
        let position = SectionPosition::from_number(section.number.as_deref());
        let title = title_inlines(section.title.as_deref());
        let blocks = self.convert_nodes(&section.children)?;
        Ok(Block::Section(SchemaSection {
            id,
            level: section.level.max(1),
            level_name: position.level_name,
            index: position.index,
            label: position.label,
            title,
            blocks,
        }))
    }

    fn convert_nodes(&mut self, nodes: &[Node]) -> Result<Vec<Block>> {
        let mut blocks = Vec::new();
        for node in nodes {
            blocks.extend(self.convert_node(node)?);
        }
        Ok(blocks)
    }

    fn convert_node(&mut self, node: &Node) -> Result<Vec<Block>> {
        match node {
            Node::Section(section) => Ok(vec![self.convert_section(section)?]),
            Node::Paragraph(paragraph) => Ok(vec![self.convert_paragraph(paragraph)]),
            Node::InlineRun(run) => {
                let id = self.ids.alloc(None, "para");
                Ok(vec![Block::Para(Para {
                    id,
                    inlines: inline_from_run(run),
                })])
            }
            Node::Heading(heading) => {
                let id = self.ids.alloc(heading.id.as_deref(), "sec");
                let position = SectionPosition::from_number(heading.number.as_deref());
                Ok(vec![Block::Section(SchemaSection {
                    id,
                    level: heading.level.max(1),
                    level_name: position.level_name,
                    index: position.index,
                    label: position.label,
                    title: title_inlines(Some(&heading.title)),
                    blocks: Vec::new(),
                })])
            }
            Node::Hyperlink(hyperlink) => {
                let id = self.ids.alloc(hyperlink.id.as_deref(), "para");
                let mut inner = Vec::new();
                for run in &hyperlink.runs {
                    inner.extend(inline_from_run(run));
                }
                let target = hyperlink.target.trim();
                let inlines = if target.is_empty() {
                    inner
                } else {
                    vec![Inline::Link(Link {
                        target: target.to_string(),
                        inlines: inner,
                    })]
                };
                Ok(vec![Block::Para(Para { id, inlines })])
            }
            Node::Formula(formula) => {
                let id = self.ids.alloc(None, "formula");
                let mathml = if formula.mathml.trim().is_empty()
                    && !formula.text_fallback.trim().is_empty()
                {
                    formula.text_fallback.clone()
                } else {
                    formula.mathml.clone()
                };
                Ok(vec![Block::Formula(SchemaFormula { id, mathml })])
            }
            Node::Preformatted(preformatted) => Ok(vec![self.convert_preformatted(preformatted)]),
            Node::PageBreak(page_break) => Ok(vec![Block::Construct(Construct {
                id: self.ids.alloc(page_break.id.as_deref(), "pagebreak"),
                role: "page_break".to_string(),
                data: None,
            })]),
            Node::Footnote(footnote) => {
                let id = self.register_footnote(footnote);
                let blocks = self.convert_nodes(&footnote.body)?;
                Ok(vec![Block::Note(SchemaNote { id, blocks })])
            }
            Node::IndexEntry(entry) => {
                let mut data = Map::new();
                data.insert("term".to_string(), Value::String(entry.term.clone()));
                data.insert(
                    "page_numbers".to_string(),
                    Value::Array(
                        entry
                            .page_numbers
                            .iter()
                            .map(|number| Value::from(*number))
                            .collect(),
                    ),
                );
                data.insert(
                    "see_also".to_string(),
                    Value::Array(entry.see_also.iter().cloned().map(Value::String).collect()),
                );
                data.insert(
                    "style_id".to_string(),
                    Value::String(entry.style_id.clone()),
                );
                Ok(vec![Block::Construct(Construct {
                    id: self.ids.alloc(None, "index"),
                    role: "index_entry".to_string(),
                    data: Some(data),
                })])
            }
            Node::FormField(field) => {
                let mut data = Map::new();
                data.insert(
                    "field_type".to_string(),
                    Value::String(field.field_type.clone()),
                );
                data.insert("name".to_string(), Value::String(field.name.clone()));
                if let Some(value) = &field.value {
                    data.insert("value".to_string(), value.clone());
                }
                data.insert("page_number".to_string(), Value::from(field.page_number));
                data.insert("x".to_string(), number_value(field.x));
                data.insert("y".to_string(), number_value(field.y));
                data.insert("width".to_string(), number_value(field.width));
                data.insert("height".to_string(), number_value(field.height));
                data.insert(
                    "style_id".to_string(),
                    Value::String(field.style_id.clone()),
                );
                Ok(vec![Block::Construct(Construct {
                    id: self.ids.alloc(None, "form"),
                    role: "form_field".to_string(),
                    data: Some(data),
                })])
            }
            Node::Table(table) => self.convert_table(table),
            Node::List(list) => Ok(vec![self.convert_list(list)?]),
            Node::Image(image) => {
                let id = self.ids.alloc(image.id.as_deref(), "figure");
                Ok(vec![Block::Figure(Figure {
                    id,
                    content: figure_content(image),
                    caption: None,
                })])
            }
            Node::Note(note) => Ok(vec![self.convert_note(note)?]),
            Node::Example(example) => Ok(vec![self.convert_example(example)?]),
            Node::TermEntry(entry) => Ok(vec![self.convert_term_entry(entry)?]),
            Node::FigureGroup(group) => self.convert_figure_group(group),
            Node::BibliographyItem(item) => Ok(vec![self.convert_bibliography_item(item)?]),
            Node::Annotation(annotation) => {
                let converted = self.convert_annotation(annotation)?;
                self.annotations.push(converted);
                Ok(Vec::new())
            }
            Node::Text(text) => {
                let id = self.ids.alloc(None, "para");
                Ok(vec![Block::Para(Para {
                    id,
                    inlines: vec![text_inline(text.clone())],
                })])
            }
        }
    }

    fn convert_paragraph(&mut self, paragraph: &Paragraph) -> Block {
        let id = self.ids.alloc(paragraph.id.as_deref(), "para");
        let inlines = self.convert_paragraph_inlines(paragraph);
        Block::Para(Para { id, inlines })
    }

    fn convert_paragraph_inlines(&mut self, paragraph: &Paragraph) -> Vec<Inline> {
        struct Pending {
            raw: String,
            note_id: String,
            marker: Option<String>,
            emitted: bool,
        }

        let mut pending: Vec<Pending> = Vec::new();
        for raw in &paragraph.footnote_refs {
            let (note_id, marker) = self.resolve_footnote_ref(raw);
            pending.push(Pending {
                raw: raw.clone(),
                note_id,
                marker,
                emitted: false,
            });
        }

        let mut inlines = Vec::new();
        for run in &paragraph.inline_runs {
            if run.baseline_shift == BaselineShift::Sup {
                let matched = pending.iter_mut().find(|entry| {
                    !entry.emitted
                        && (entry.raw == run.text
                            || entry.marker.as_deref() == Some(run.text.as_str()))
                });
                if let Some(entry) = matched {
                    entry.emitted = true;
                    inlines.push(Inline::NoteRef(NoteRef {
                        annotation_id: entry.note_id.clone(),
                    }));
                    continue;
                }
            }
            inlines.extend(inline_from_run(run));
        }
        for entry in pending {
            if !entry.emitted {
                inlines.push(Inline::NoteRef(NoteRef {
                    annotation_id: entry.note_id,
                }));
            }
        }
        inlines
    }

    fn convert_preformatted(&mut self, preformatted: &Preformatted) -> Block {
        let id = self.ids.alloc(preformatted.id.as_deref(), "textblock");
        let text = preformatted.lines.join("\n");
        let inlines = if text.is_empty() {
            Vec::new()
        } else if let Some(language) = trimmed_non_empty_opt(preformatted.language.as_deref()) {
            let role = name_value(&format!("language-{language}"))
                .unwrap_or_else(|| "preformatted".to_string());
            vec![Inline::Span(Span {
                id: None,
                role,
                inlines: vec![text_inline(text)],
            })]
        } else {
            vec![text_inline(text)]
        };
        Block::TextBlock(TextBlock { id, inlines })
    }

    fn convert_list(&mut self, list: &List) -> Result<Block> {
        let id = self.ids.alloc(list.id.as_deref(), "list");
        let ordered = Some(list.kind.trim() == "ordered");
        let mut items = Vec::with_capacity(list.items.len());
        for item in &list.items {
            let item_id = self.ids.alloc(None, "li");
            let mut blocks = Vec::new();
            if let Some(marker) = trimmed_non_empty_opt(item.marker.as_deref()) {
                let marker_id = self.ids.alloc(None, "li-label");
                blocks.push(Block::Para(Para {
                    id: marker_id,
                    inlines: vec![text_inline(marker)],
                }));
            }
            blocks.extend(self.convert_nodes(&item.content)?);
            items.push(SchemaListItem {
                id: item_id,
                blocks: Some(blocks),
                inlines: None,
            });
        }
        Ok(Block::List(SchemaList { id, ordered, items }))
    }

    fn convert_table(&mut self, table: &Table) -> Result<Vec<Block>> {
        let id = self.ids.alloc(table.id.as_deref(), "table");
        let mut footnote_ids = Vec::with_capacity(table.footnotes.len());
        for footnote in &table.footnotes {
            footnote_ids.push(self.register_footnote(footnote));
        }

        let mut rows = Vec::with_capacity(table.header.len() + table.body.len());
        for row in table.header.iter().chain(table.body.iter()) {
            rows.push(self.convert_table_row(row)?);
        }
        let header_rows = if table.header.is_empty() {
            None
        } else {
            Some(u32::try_from(table.header.len()).unwrap_or(u32::MAX))
        };

        let mut out = Vec::new();
        if let Some(caption) = &table.caption {
            let caption_id = self.ids.alloc(caption.id.as_deref(), "caption");
            let inlines = self.convert_paragraph_inlines(caption);
            out.push(Block::Para(Para {
                id: caption_id,
                inlines,
            }));
        }
        out.push(Block::Table(SchemaTable {
            id,
            header_rows,
            rows,
        }));
        for (footnote, note_id) in table.footnotes.iter().zip(footnote_ids) {
            let blocks = self.convert_nodes(&footnote.body)?;
            out.push(Block::Note(SchemaNote {
                id: note_id,
                blocks,
            }));
        }
        Ok(out)
    }

    fn convert_table_row(&mut self, row: &TableRow) -> Result<SchemaTableRow> {
        let row_id = self.ids.alloc(None, "row");
        let mut cells = Vec::with_capacity(row.cells.len());
        for cell in &row.cells {
            cells.push(self.convert_table_cell(cell)?);
        }
        Ok(SchemaTableRow { id: row_id, cells })
    }

    fn convert_table_cell(&mut self, cell: &TableCell) -> Result<SchemaTableCell> {
        let cell_id = self.ids.alloc(None, "cell");
        let blocks = self.convert_nodes(&cell.content)?;
        let blocks = if blocks.is_empty() {
            None
        } else {
            Some(blocks)
        };
        Ok(SchemaTableCell {
            id: cell_id,
            blocks,
            inlines: None,
            colspan: (cell.colspan > 1).then_some(cell.colspan),
            rowspan: (cell.rowspan > 1).then_some(cell.rowspan),
        })
    }

    fn convert_note(&mut self, note: &crate::content_model::Note) -> Result<Block> {
        let id = self.ids.alloc(note.id.as_deref(), "note");
        let mut blocks = Vec::new();
        if let Some(label) = trimmed_non_empty_opt(Some(note.label.as_str())).map(str::to_string) {
            let label_id = self.ids.alloc(None, "note-label");
            blocks.push(Block::Para(Para {
                id: label_id,
                inlines: vec![text_inline(label)],
            }));
        }
        blocks.extend(self.convert_nodes(&note.body)?);
        Ok(Block::Note(SchemaNote { id, blocks }))
    }

    fn convert_example(&mut self, example: &crate::content_model::Example) -> Result<Block> {
        let id = self.ids.alloc(example.id.as_deref(), "example");
        let mut blocks = Vec::new();
        if let Some(label) = trimmed_non_empty_opt(Some(example.label.as_str())).map(str::to_string)
        {
            let label_id = self.ids.alloc(None, "example-label");
            blocks.push(Block::Para(Para {
                id: label_id,
                inlines: vec![text_inline(label)],
            }));
        }
        blocks.extend(self.convert_nodes(&example.body)?);
        Ok(Block::Example(SchemaExample { id, blocks }))
    }

    fn convert_term_entry(&mut self, entry: &TermEntry) -> Result<Block> {
        let id = self.ids.alloc(entry.id.as_deref(), "def");
        let term = self.term_inlines(entry)?;
        let mut blocks = self.convert_nodes(&entry.definition)?;
        if let Some(source) = entry.source.as_deref() {
            blocks.extend(self.convert_node(source)?);
        }
        Ok(Block::Definition(Definition { id, term, blocks }))
    }

    fn term_inlines(&mut self, entry: &TermEntry) -> Result<Vec<Inline>> {
        let mut inlines = Vec::new();
        match entry.preferred.as_deref() {
            Some(Node::Paragraph(paragraph)) => {
                inlines.extend(self.convert_paragraph_inlines(paragraph));
            }
            Some(Node::InlineRun(run)) => inlines.extend(inline_from_run(run)),
            Some(Node::Text(text)) => {
                if !text.is_empty() {
                    inlines.push(text_inline(text.clone()));
                }
            }
            Some(other) => {
                let text = other.text();
                if !text.is_empty() {
                    inlines.push(text_inline(text));
                }
            }
            None => {}
        }
        let number = trimmed_non_empty_opt(entry.number.as_deref());
        if inlines.is_empty() {
            if let Some(number) = number {
                inlines.push(text_inline(number));
            }
        } else if let Some(number) = number {
            let mut combined = vec![
                Inline::Span(Span {
                    id: None,
                    role: "term_number".to_string(),
                    inlines: vec![text_inline(number)],
                }),
                text_inline(" "),
            ];
            combined.extend(inlines);
            inlines = combined;
        }
        Ok(inlines)
    }

    fn convert_figure_group(&mut self, group: &FigureGroup) -> Result<Vec<Block>> {
        let explicit_id = group
            .id
            .as_deref()
            .or_else(|| group.image.as_ref().and_then(|image| image.id.as_deref()));
        let id = self.ids.alloc(explicit_id, "figure");
        let caption = group
            .caption
            .as_ref()
            .map(|paragraph| self.convert_paragraph_inlines(paragraph));
        match &group.image {
            Some(image) => Ok(vec![Block::Figure(Figure {
                id,
                content: figure_content(image),
                caption,
            })]),
            None => {
                if let Some(inlines) = caption {
                    Ok(vec![Block::Para(Para { id, inlines })])
                } else {
                    Ok(vec![Block::Construct(Construct {
                        id,
                        role: "figure".to_string(),
                        data: None,
                    })])
                }
            }
        }
    }

    fn convert_bibliography_item(
        &mut self,
        item: &crate::content_model::BibliographyItem,
    ) -> Result<Block> {
        let id = self.ids.alloc(item.id.as_deref(), "bibitem");
        let mut data = Map::new();
        if let Some(tag) = trimmed_non_empty_opt(item.tag.as_deref()) {
            data.insert("tag".to_string(), Value::String(tag.to_string()));
        }
        if let Some(paragraph) = &item.formattedref {
            let inlines = self.convert_paragraph_inlines(paragraph);
            data.insert(
                "text".to_string(),
                Value::String(inlines_plain_text(&inlines)),
            );
            data.insert("inlines".to_string(), serde_json::to_value(&inlines)?);
        }
        data.insert("style_id".to_string(), Value::String(item.style_id.clone()));
        Ok(Block::Construct(Construct {
            id,
            role: "bibliography_item".to_string(),
            data: Some(data),
        }))
    }
}

// ---------------------------------------------------------------------------
// Metadata
// ---------------------------------------------------------------------------

fn convert_meta(document: &Document) -> Result<Meta> {
    let metadata = &document.metadata;
    let id_raw = metadata
        .get("id")
        .or_else(|| metadata.get("docidentifier"))
        .and_then(scalar_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());
    let id = id_raw.map(|raw| normalize_reference_id(&raw));
    let title = metadata
        .get("title")
        .or_else(|| metadata.get("title_main"))
        .and_then(scalar_string);
    let lang = metadata
        .get("lang")
        .or_else(|| metadata.get("language"))
        .and_then(scalar_string);
    let direction = match metadata.get("direction") {
        Some(value) if !value.is_null() => Some(parse_direction_meta(value)?),
        _ => None,
    };
    let genre = match metadata.get("genre") {
        Some(value) if !value.is_null() => Some(parse_genre_meta(value)?),
        _ => None,
    };
    let contributors = match metadata.get("contributors") {
        Some(value) if !value.is_null() => convert_contributors(value)?,
        _ => None,
    };
    let mut extra = Map::new();
    for (key, value) in metadata {
        if matches!(
            key.as_str(),
            "id" | "title" | "lang" | "direction" | "genre" | "contributors"
        ) {
            continue;
        }
        extra.insert(key.clone(), value.clone());
    }
    Ok(Meta {
        id,
        title,
        lang,
        direction,
        genre,
        contributors,
        extra,
    })
}

fn parse_direction_meta(value: &Value) -> Result<Direction> {
    let raw = scalar_string(value).ok_or_else(|| {
        ModelError::Validation("metadata \"direction\" must be a string".to_string())
    })?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "ltr" => Ok(Direction::Ltr),
        "rtl" => Ok(Direction::Rtl),
        other => Err(ModelError::Validation(format!(
            "unsupported metadata direction \"{other}\""
        ))),
    }
}

fn parse_genre_meta(value: &Value) -> Result<Genre> {
    let raw = scalar_string(value)
        .ok_or_else(|| ModelError::Validation("metadata \"genre\" must be a string".to_string()))?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "poetry" => Ok(Genre::Poetry),
        "prose" => Ok(Genre::Prose),
        "mixed" => Ok(Genre::Mixed),
        "drama" => Ok(Genre::Drama),
        other => Err(ModelError::Validation(format!(
            "unsupported metadata genre \"{other}\""
        ))),
    }
}

fn convert_contributors(value: &Value) -> Result<Option<Vec<Contributor>>> {
    match value {
        Value::Array(items) => {
            if items.is_empty() {
                return Ok(None);
            }
            let mut contributors = Vec::with_capacity(items.len());
            for item in items {
                contributors.push(convert_contributor(item)?);
            }
            Ok(Some(contributors))
        }
        _ => Err(ModelError::Validation(
            "metadata \"contributors\" must be an array".to_string(),
        )),
    }
}

fn convert_contributor(value: &Value) -> Result<Contributor> {
    match value {
        Value::String(text) => {
            if text.trim().is_empty() {
                return Err(ModelError::Validation(
                    "contributor reference must not be empty".to_string(),
                ));
            }
            Ok(Contributor {
                reference: text.clone(),
                role: None,
                extra: Map::new(),
            })
        }
        Value::Object(map) => {
            let reference = map
                .get("ref")
                .or_else(|| map.get("id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
                .ok_or_else(|| {
                    ModelError::Validation(
                        "contributor object requires a non-empty string \"ref\"".to_string(),
                    )
                })?;
            let role = map
                .get("role")
                .and_then(scalar_string)
                .filter(|text| !text.is_empty());
            let mut extra = Map::new();
            for (key, item) in map {
                if key != "ref" && key != "role" {
                    extra.insert(key.clone(), item.clone());
                }
            }
            Ok(Contributor {
                reference,
                role,
                extra,
            })
        }
        _ => Err(ModelError::Validation(
            "contributor must be a string or an object".to_string(),
        )),
    }
}

// ---------------------------------------------------------------------------
// Annotations
// ---------------------------------------------------------------------------

fn convert_annotation_target(target: &AnnotationTarget) -> Result<Target> {
    match target {
        AnnotationTarget::Text(raw) => parse_target_text(raw),
        AnnotationTarget::Map(map) => parse_target_map(map),
    }
}

fn parse_target_text(raw: &str) -> Result<Target> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(ModelError::Validation(
            "annotation target string is empty".to_string(),
        ));
    }
    let parsed = parse_target(text).or_else(|| parse_extended_target(text));
    match parsed {
        Some(target) => validate_target(target, text),
        None => Err(ModelError::Validation(format!(
            "unsupported annotation target \"{text}\""
        ))),
    }
}

/// Parses the `@[quote]`, `@N[quote]`, `@verse:L` and `@position:L`
/// spellings added on top of [`crate::cham::parse_target`].
fn parse_extended_target(text: &str) -> Option<Target> {
    let rest = text.strip_prefix('@')?;
    if let Some(after) = rest.strip_prefix('[') {
        let quote = after.strip_suffix(']')?;
        if quote.is_empty() || quote.contains(']') {
            return None;
        }
        return Some(Target::TextQuote {
            quote: quote.to_string(),
            verse_hint: None,
        });
    }
    let digits_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits_len > 0 {
        let digits = &rest[..digits_len];
        if let Some(after) = rest[digits_len..].strip_prefix('[') {
            let quote = after.strip_suffix(']')?;
            if quote.is_empty() || quote.contains(']') {
                return None;
            }
            let hint = digits.parse::<u32>().ok()?;
            return Some(Target::TextQuote {
                quote: quote.to_string(),
                verse_hint: Some(hint),
            });
        }
    }
    for prefix in ["verse:", "position:"] {
        if let Some(spec) = rest.strip_prefix(prefix) {
            if !spec.is_empty() && spec.bytes().all(|byte| byte.is_ascii_digit()) {
                let line = spec.parse::<u32>().ok()?;
                return Some(Target::VerseRange {
                    line,
                    char: Some(0),
                    end: None,
                    whole: None,
                });
            }
            return None;
        }
    }
    None
}

fn validate_target(target: Target, raw: &str) -> Result<Target> {
    match &target {
        Target::Marker { marker_id } if *marker_id == 0 => Err(ModelError::Validation(format!(
            "annotation marker target \"{raw}\" must have a positive marker id"
        ))),
        Target::TextQuote { quote, .. } if quote.is_empty() => Err(ModelError::Validation(
            format!("annotation text-quote target \"{raw}\" must have a non-empty quote"),
        )),
        Target::CharRange { node, .. } if node.is_empty() => Err(ModelError::Validation(format!(
            "annotation char-range target \"{raw}\" must have a non-empty node"
        ))),
        _ => Ok(target),
    }
}

fn parse_target_map(map: &Map<String, Value>) -> Result<Target> {
    if map.is_empty() {
        return Err(ModelError::Validation(
            "annotation target hash is empty".to_string(),
        ));
    }
    if let Some(type_value) = map.get("type") {
        let type_name = type_value.as_str().ok_or_else(|| {
            ModelError::Validation("annotation target \"type\" must be a string".to_string())
        })?;
        return parse_typed_target_map(map, type_name);
    }
    if map.contains_key("node") {
        let node = map.get("node").and_then(Value::as_str).ok_or_else(|| {
            ModelError::Validation("annotation target \"node\" must be a string".to_string())
        })?;
        let (start, end) = parse_char_range(map)?;
        let marker_id = optional_u32_field(map, &["marker_id", "markerId"], "marker_id")?;
        if marker_id == Some(0) {
            return Err(ModelError::Validation(
                "annotation target \"marker_id\" must be positive".to_string(),
            ));
        }
        return Ok(Target::CharRange {
            node: normalize_target_node(node)?,
            start,
            end,
            marker_id,
        });
    }
    if map.contains_key("marker_id") || map.contains_key("markerId") {
        let marker_id = required_u32_field(map, &["marker_id", "markerId"], "marker_id")?;
        if marker_id == 0 {
            return Err(ModelError::Validation(
                "annotation target \"marker_id\" must be positive".to_string(),
            ));
        }
        return Ok(Target::Marker { marker_id });
    }
    if map.contains_key("line") {
        return verse_range_from_map(map);
    }
    if map.contains_key("quote") {
        return text_quote_from_map(map);
    }
    if let Some(raw) = map.get("target").and_then(Value::as_str) {
        if let Some(node_ref) = parse_node_ref(raw) {
            return Ok(Target::NodeRef { target: node_ref });
        }
    }
    Err(ModelError::Validation(
        "unsupported annotation target object".to_string(),
    ))
}

fn parse_typed_target_map(map: &Map<String, Value>, type_name: &str) -> Result<Target> {
    match type_name {
        "marker" => {
            let marker_id = required_u32_field(map, &["marker_id", "markerId"], "marker_id")?;
            if marker_id == 0 {
                return Err(ModelError::Validation(
                    "annotation target \"marker_id\" must be positive".to_string(),
                ));
            }
            Ok(Target::Marker { marker_id })
        }
        "char_range" | "char-range" => {
            let node = map.get("node").and_then(Value::as_str).ok_or_else(|| {
                ModelError::Validation(
                    "annotation char_range target requires a string \"node\"".to_string(),
                )
            })?;
            let start = required_u32_field(map, &["start"], "start")?;
            let end = required_u32_field(map, &["end"], "end")?;
            let marker_id = optional_u32_field(map, &["marker_id", "markerId"], "marker_id")?;
            if marker_id == Some(0) {
                return Err(ModelError::Validation(
                    "annotation target \"marker_id\" must be positive".to_string(),
                ));
            }
            Ok(Target::CharRange {
                node: normalize_target_node(node)?,
                start,
                end,
                marker_id,
            })
        }
        "node_ref" | "node-ref" => {
            let raw = map.get("target").and_then(Value::as_str).ok_or_else(|| {
                ModelError::Validation(
                    "annotation node_ref target requires a string \"target\"".to_string(),
                )
            })?;
            parse_node_ref(raw)
                .map(|target| Target::NodeRef { target })
                .ok_or_else(|| {
                    ModelError::Validation(format!(
                        "unsupported annotation node_ref target \"{raw}\""
                    ))
                })
        }
        "title" => Ok(Target::NodeRef {
            target: NodeRefTarget::Title,
        }),
        "full" => Ok(Target::NodeRef {
            target: NodeRefTarget::Full,
        }),
        "verse_range" | "verse-range" | "verse" | "verse-all" => {
            if type_name == "verse-all" {
                let line = required_u32_field(map, &["line"], "line")?;
                return Ok(Target::VerseRange {
                    line,
                    char: None,
                    end: None,
                    whole: Some(true),
                });
            }
            verse_range_from_map(map)
        }
        "text_quote" | "text-quote" | "text" => text_quote_from_map(map),
        other => Err(ModelError::Validation(format!(
            "unsupported annotation target type \"{other}\""
        ))),
    }
}

fn parse_node_ref(raw: &str) -> Option<NodeRefTarget> {
    match raw.trim() {
        "title" => Some(NodeRefTarget::Title),
        "full" => Some(NodeRefTarget::Full),
        _ => None,
    }
}

fn parse_char_range(map: &Map<String, Value>) -> Result<(u32, u32)> {
    if let Some(range) = map
        .get("offset_range")
        .or_else(|| map.get("offsetRange"))
        .or_else(|| map.get("range"))
    {
        let items = range.as_array().ok_or_else(|| {
            ModelError::Validation(
                "annotation target \"offset_range\" must be an array of two integers".to_string(),
            )
        })?;
        if items.len() != 2 {
            return Err(ModelError::Validation(
                "annotation target \"offset_range\" must have exactly two entries".to_string(),
            ));
        }
        let start = items.first().ok_or_else(|| {
            ModelError::Validation(
                "annotation target \"offset_range\" must have exactly two entries".to_string(),
            )
        })?;
        let end = items.get(1).ok_or_else(|| {
            ModelError::Validation(
                "annotation target \"offset_range\" must have exactly two entries".to_string(),
            )
        })?;
        return Ok((
            value_as_u32(start, "offset_range[0]")?,
            value_as_u32(end, "offset_range[1]")?,
        ));
    }
    let start = map
        .get("start")
        .or_else(|| map.get("offset"))
        .ok_or_else(|| {
            ModelError::Validation(
                "annotation char_range target requires \"offset_range\" or \"start\"".to_string(),
            )
        })?;
    let end = map.get("end").ok_or_else(|| {
        ModelError::Validation("annotation char_range target requires \"end\"".to_string())
    })?;
    Ok((value_as_u32(start, "start")?, value_as_u32(end, "end")?))
}

fn verse_range_from_map(map: &Map<String, Value>) -> Result<Target> {
    let line = required_u32_field(map, &["line"], "line")?;
    let char = optional_u32_field(map, &["char"], "char")?;
    let end = optional_u32_field(map, &["end"], "end")?;
    let whole = optional_bool_field(map, &["whole"], "whole")?;
    Ok(Target::VerseRange {
        line,
        char,
        end,
        whole,
    })
}

fn text_quote_from_map(map: &Map<String, Value>) -> Result<Target> {
    let quote = map.get("quote").and_then(Value::as_str).ok_or_else(|| {
        ModelError::Validation(
            "annotation text-quote target requires a string \"quote\"".to_string(),
        )
    })?;
    if quote.is_empty() {
        return Err(ModelError::Validation(
            "annotation text-quote target must have a non-empty quote".to_string(),
        ));
    }
    let verse_hint = optional_u32_field(map, &["verse_hint", "verseHint"], "verse_hint")?;
    Ok(Target::TextQuote {
        quote: quote.to_string(),
        verse_hint,
    })
}

fn normalize_target_node(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ModelError::Validation(
            "annotation target \"node\" must not be empty".to_string(),
        ));
    }
    Ok(normalize_reference_id(trimmed))
}

fn required_u32_field(map: &Map<String, Value>, names: &[&str], field: &str) -> Result<u32> {
    let value = names
        .iter()
        .find_map(|name| map.get(*name))
        .ok_or_else(|| ModelError::Validation(format!("annotation target requires \"{field}\"")))?;
    value_as_u32(value, field)
}

fn optional_u32_field(
    map: &Map<String, Value>,
    names: &[&str],
    field: &str,
) -> Result<Option<u32>> {
    let Some(value) = names.iter().find_map(|name| map.get(*name)) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(value_as_u32(value, field)?))
}

fn optional_bool_field(
    map: &Map<String, Value>,
    names: &[&str],
    field: &str,
) -> Result<Option<bool>> {
    let Some(value) = names.iter().find_map(|name| map.get(*name)) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    value.as_bool().map(Some).ok_or_else(|| {
        ModelError::Validation(format!("annotation target \"{field}\" must be a boolean"))
    })
}

fn value_as_u32(value: &Value, field: &str) -> Result<u32> {
    value
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
        .ok_or_else(|| {
            ModelError::Validation(format!(
                "annotation target \"{field}\" must be a non-negative integer"
            ))
        })
}

fn convert_params(params: &BTreeMap<String, Value>) -> Result<Option<BTreeMap<String, String>>> {
    if params.is_empty() {
        return Ok(None);
    }
    let mut out = BTreeMap::new();
    for (key, value) in params {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(flag) => flag.to_string(),
            Value::Null => continue,
            other => serde_json::to_string(other)?,
        };
        out.insert(key.clone(), text);
    }
    if out.is_empty() {
        Ok(None)
    } else {
        Ok(Some(out))
    }
}

fn convert_headword(value: &Value) -> Result<Headword> {
    match value {
        Value::String(text) => Ok(Headword::Text(text.clone())),
        Value::Number(number) => Ok(Headword::Text(number.to_string())),
        Value::Bool(flag) => Ok(Headword::Text(flag.to_string())),
        Value::Array(_) => Ok(Headword::Inlines(convert_inline_value(value, "headword")?)),
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                Ok(Headword::Text(text.to_string()))
            } else if let Some(inlines) = map.get("inlines") {
                Ok(Headword::Inlines(convert_inline_value(
                    inlines, "headword",
                )?))
            } else {
                Err(ModelError::Validation(
                    "annotation headword object must contain \"text\" or \"inlines\"".to_string(),
                ))
            }
        }
        Value::Null => Ok(Headword::Text(String::new())),
    }
}

fn convert_payload(value: &Value) -> Result<Payload> {
    match value {
        Value::String(text) => Ok(Payload::Text(text.clone())),
        Value::Number(number) => Ok(Payload::Text(number.to_string())),
        Value::Bool(flag) => Ok(Payload::Text(flag.to_string())),
        Value::Array(_) => Ok(Payload::Inlines(convert_inline_value(value, "payload")?)),
        Value::Object(map) => {
            if let Some(resource) = map.get("resource").and_then(Value::as_str) {
                Ok(Payload::Image(ImageRef {
                    resource: resource.to_string(),
                    alt: map.get("alt").and_then(Value::as_str).map(str::to_string),
                    width: optional_f64_field(map, "width")?,
                    height: optional_f64_field(map, "height")?,
                }))
            } else if let Some(text) = map.get("text").and_then(Value::as_str) {
                Ok(Payload::Text(text.to_string()))
            } else if let Some(inlines) = map.get("inlines") {
                Ok(Payload::Inlines(convert_inline_value(inlines, "payload")?))
            } else {
                Err(ModelError::Validation(
                    "annotation payload object must contain \"resource\", \"text\" or \"inlines\""
                        .to_string(),
                ))
            }
        }
        Value::Null => Ok(Payload::Text(String::new())),
    }
}

fn convert_value_or_inlines(value: &Value) -> Result<ValueOrInlines> {
    match value {
        Value::String(text) => Ok(ValueOrInlines::Text(text.clone())),
        Value::Number(number) => Ok(ValueOrInlines::Text(number.to_string())),
        Value::Bool(flag) => Ok(ValueOrInlines::Text(flag.to_string())),
        Value::Array(_) => Ok(ValueOrInlines::Inlines(convert_inline_value(
            value, "value",
        )?)),
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                Ok(ValueOrInlines::Text(text.to_string()))
            } else if let Some(inlines) = map.get("inlines") {
                Ok(ValueOrInlines::Inlines(convert_inline_value(
                    inlines, "value",
                )?))
            } else {
                Err(ModelError::Validation(
                    "annotation value object must contain \"text\" or \"inlines\"".to_string(),
                ))
            }
        }
        Value::Null => Ok(ValueOrInlines::Text(String::new())),
    }
}

fn convert_inline_value(value: &Value, field: &str) -> Result<Vec<Inline>> {
    let items = value.as_array().ok_or_else(|| {
        ModelError::Validation(format!(
            "annotation {field} must be an array of inline objects or strings"
        ))
    })?;
    let mut inlines = Vec::with_capacity(items.len());
    for item in items {
        inlines.extend(convert_json_inline_item(item, field)?);
    }
    Ok(inlines)
}

fn convert_json_inline_item(item: &Value, field: &str) -> Result<Vec<Inline>> {
    match item {
        Value::String(text) => Ok(vec![text_inline(text.clone())]),
        Value::Number(number) => Ok(vec![text_inline(number.to_string())]),
        Value::Bool(flag) => Ok(vec![text_inline(flag.to_string())]),
        Value::Object(map) => {
            if map.contains_key("type") {
                let inline: Inline =
                    serde_json::from_value(Value::Object(map.clone())).map_err(|err| {
                        ModelError::Validation(format!(
                            "annotation {field} inline is malformed: {err}"
                        ))
                    })?;
                return Ok(vec![inline]);
            }
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                let style_id = map
                    .get("style_id")
                    .and_then(Value::as_str)
                    .unwrap_or("inline")
                    .to_string();
                let href = map.get("href").and_then(Value::as_str).map(str::to_string);
                let baseline_shift = match map.get("baseline_shift").and_then(Value::as_str) {
                    Some("sub") | Some("subscript") => BaselineShift::Sub,
                    Some("sup") | Some("superscript") => BaselineShift::Sup,
                    _ => BaselineShift::Normal,
                };
                let font_size_scale = map
                    .get("font_size_scale")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                let run = InlineRun {
                    text: text.to_string(),
                    style_id,
                    href,
                    baseline_shift,
                    font_size_scale,
                };
                return Ok(inline_from_run(&run));
            }
            Err(ModelError::Validation(format!(
                "annotation {field} inline object must contain \"type\" or \"text\""
            )))
        }
        _ => Err(ModelError::Validation(format!(
            "annotation {field} inline must be a string or an object"
        ))),
    }
}

fn optional_f64_field(map: &Map<String, Value>, field: &str) -> Result<Option<f64>> {
    match map.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_f64().map(Some).ok_or_else(|| {
            ModelError::Validation(format!("annotation payload \"{field}\" must be a number"))
        }),
    }
}

// ---------------------------------------------------------------------------
// Inline and block helpers
// ---------------------------------------------------------------------------

/// Maps a runtime [`InlineRun`] to schema inlines.
///
/// Plain styles (`inline`, `body`, empty) and `link` (with an href) become
/// text/link; every other style id becomes a span role; sub/superscript
/// baseline shifts add a `sub`/`sup` span without duplicating the
/// `subscript` / `superscript` styles.
fn inline_from_run(run: &InlineRun) -> Vec<Inline> {
    let style = run.style_id.trim();
    let href = run
        .href
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let mut role: Option<String> = match style {
        "" | "inline" | "body" | "link" => None,
        "subscript" => Some("sub".to_string()),
        "superscript" => Some("sup".to_string()),
        other => Some(other.to_string()),
    };
    if style == "link" && href.is_none() {
        role = Some("link".to_string());
    }

    let mut inner = vec![text_inline(run.text.clone())];
    let mut applied_role: Option<String> = None;
    if let Some(role_name) = role.as_deref().and_then(name_value) {
        inner = vec![Inline::Span(Span {
            id: None,
            role: role_name.clone(),
            inlines: inner,
        })];
        applied_role = Some(role_name);
    }
    let shift_role = match run.baseline_shift {
        BaselineShift::Normal => None,
        BaselineShift::Sub => Some("sub"),
        BaselineShift::Sup => Some("sup"),
    };
    if let Some(shift_role) = shift_role {
        if applied_role.as_deref() != Some(shift_role) {
            inner = vec![Inline::Span(Span {
                id: None,
                role: shift_role.to_string(),
                inlines: inner,
            })];
        }
    }
    match href {
        Some(href) => vec![Inline::Link(Link {
            target: href.to_string(),
            inlines: inner,
        })],
        None => inner,
    }
}

fn text_inline(text: impl Into<String>) -> Inline {
    Inline::Text(TextInline { text: text.into() })
}

fn title_inlines(title: Option<&str>) -> Vec<Inline> {
    match title {
        Some(text) if !text.trim().is_empty() => vec![text_inline(text)],
        _ => Vec::new(),
    }
}

struct SectionPosition {
    level_name: Option<String>,
    index: Option<u32>,
    label: Option<String>,
}

impl SectionPosition {
    /// Derives the schema position fields from the runtime `Section.number`.
    /// `label` is the number itself; `index` is the trailing numeric segment
    /// of a dotted number. The runtime model carries no hierarchy level name,
    /// so `level_name` is left unset.
    fn from_number(number: Option<&str>) -> Self {
        let Some(number) = trimmed_non_empty_opt(number) else {
            return Self {
                level_name: None,
                index: None,
                label: None,
            };
        };
        let index = number
            .rsplit('.')
            .next()
            .and_then(|segment| segment.trim().parse::<u32>().ok());
        Self {
            level_name: None,
            index,
            label: Some(number.to_string()),
        }
    }
}

fn figure_content(image: &Image) -> FigureContent {
    if let Some(drawing) = image.src.strip_prefix("inline-svg:") {
        if !drawing.trim().is_empty() {
            return FigureContent::Drawing {
                drawing: drawing.to_string(),
            };
        }
    }
    FigureContent::Image(ImageRef {
        resource: image.src.clone(),
        alt: image.alt.clone(),
        width: image.width,
        height: image.height,
    })
}

fn inlines_plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) => out.push_str(&text.text),
            Inline::Span(span) => out.push_str(&inlines_plain_text(&span.inlines)),
            Inline::Link(link) => out.push_str(&inlines_plain_text(&link.inlines)),
            Inline::Ruby(Ruby { base, annotation }) => {
                out.push_str(&inlines_plain_text(base));
                out.push_str(&inlines_plain_text(annotation));
            }
            Inline::Xref(Xref { target, text }) => {
                if let Some(text) = text {
                    out.push_str(text);
                } else if let XrefTarget::Text(target) = target {
                    out.push_str(target);
                }
            }
            Inline::NoteRef(note_ref) => out.push_str(&note_ref.annotation_id),
        }
    }
    out
}

fn trimmed_non_empty(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn trimmed_non_empty_opt(text: Option<&str>) -> Option<&str> {
    text.and_then(trimmed_non_empty)
}

fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn number_value(value: f64) -> Value {
    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}

/// Truncates a schema `name` (role or level name): trimmed, non-empty, at
/// most 256 characters.
fn name_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let name: String = trimmed.chars().take(256).collect();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

struct IdAllocator {
    used: BTreeSet<String>,
    counters: BTreeMap<&'static str, u32>,
}

impl IdAllocator {
    fn new() -> Self {
        Self {
            used: BTreeSet::new(),
            counters: BTreeMap::new(),
        }
    }

    /// Allocates an id: the sanitized explicit id when it is usable and not
    /// already taken (deduplicated with a deterministic suffix), otherwise
    /// `{prefix}-{n}`.
    fn alloc(&mut self, explicit: Option<&str>, prefix: &'static str) -> String {
        if let Some(raw) = explicit {
            if let Some(candidate) = sanitize_explicit_id(raw) {
                let id = self.dedupe(candidate);
                self.used.insert(id.clone());
                return id;
            }
        }
        self.next_generated(prefix)
    }

    fn next_generated(&mut self, prefix: &'static str) -> String {
        let counter = self.counters.entry(prefix).or_insert(0);
        loop {
            *counter += 1;
            let candidate = format!("{prefix}-{counter}");
            if !self.used.contains(&candidate) {
                self.used.insert(candidate.clone());
                return candidate;
            }
        }
    }

    fn dedupe(&self, candidate: String) -> String {
        if !self.used.contains(&candidate) {
            return candidate;
        }
        let mut suffix: u32 = 2;
        loop {
            let attempted = format!("{candidate}-{suffix}");
            if !self.used.contains(&attempted) {
                return attempted;
            }
            suffix = suffix.saturating_add(1);
        }
    }
}

fn is_valid_id(text: &str) -> bool {
    if text.is_empty() || text.len() > 256 {
        return false;
    }
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-'))
}

fn fnv1a_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Normalizes an explicit id to the Content schema id grammar. Returns
/// `None` when nothing usable remains (the caller falls back to a generated
/// counter id).
fn sanitize_explicit_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if is_valid_id(trimmed) {
        return Some(trimmed.to_string());
    }
    if trimmed.is_empty() {
        return None;
    }
    let mut cleaned = String::with_capacity(trimmed.len());
    let mut replaced = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-') {
            cleaned.push(ch);
        } else {
            replaced = true;
            if !cleaned.ends_with('-') {
                cleaned.push('-');
            }
        }
    }
    let cleaned = cleaned.trim_matches('-');
    if cleaned.is_empty() {
        return None;
    }
    let first_ok = cleaned
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_');
    if !first_ok {
        return None;
    }
    let truncated = cleaned.len() > 200;
    let mut candidate = if truncated {
        cleaned.chars().take(200).collect::<String>()
    } else {
        cleaned.to_string()
    };
    if replaced || truncated {
        candidate.push('-');
        candidate.push_str(&fnv1a_hex(trimmed));
    }
    if is_valid_id(&candidate) {
        Some(candidate)
    } else {
        None
    }
}

/// Normalizes an id reference (target node, layer/contributor reference) to
/// a valid schema id without allocating or registering it.
fn normalize_reference_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(id) = sanitize_explicit_id(trimmed) {
        return id;
    }
    format!("ref-{}", fnv1a_hex(trimmed))
}
