#[path = "common/schema.rs"]
mod schema;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{json, Value};

use arrolio::common::Direction;
use arrolio::content::{
    AnnotationLayer, AnnotationNature, AnnotationRole, Block, Content, FigureContent, Genre,
    Headword, Inline, Payload, Target, ValueOrInlines,
};
use arrolio::content_bridge::to_content;
use arrolio::content_model::{
    self, Annotation as RtAnnotation, AnnotationTarget, BaselineShift, BibliographyItem, Document,
    Example, FigureGroup, Footnote, FormField, Formula, Heading, Hyperlink, Image, IndexEntry,
    InlineRun, List, ListItem, Metadata, Node, Note, PageBreak, Paragraph, Preformatted, Section,
    Table, TableCell, TableRow, TermEntry,
};
use arrolio::generic_adapter::GenericAdapter;
use arrolio::render_html::render_reflowable_html;

fn metadata(pairs: &[(&str, Value)]) -> Metadata {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect()
}

fn para(runs: Vec<InlineRun>) -> Paragraph {
    Paragraph::new(runs)
}

fn text_inlines(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) => out.push_str(&text.text),
            Inline::Span(span) => out.push_str(&text_inlines(&span.inlines)),
            Inline::Link(link) => out.push_str(&text_inlines(&link.inlines)),
            Inline::Ruby(ruby) => {
                out.push_str(&text_inlines(&ruby.base));
                out.push_str(&text_inlines(&ruby.annotation));
            }
            Inline::Xref(xref) => out.push_str(xref.text.as_deref().unwrap_or_default()),
            Inline::NoteRef(note_ref) => out.push_str(&note_ref.annotation_id),
        }
    }
    out
}

fn assert_schema_valid(content: &Content) {
    let json = serde_json::to_value(content).expect("serialize content");
    schema::validate("content", &json).expect("content validates against content.schema.json");
}

fn collect_ids(value: &Value, ids: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(id)) = map.get("id") {
                ids.push(id.clone());
            }
            for child in map.values() {
                collect_ids(child, ids);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_ids(child, ids);
            }
        }
        _ => {}
    }
}

fn assert_valid_unique_ids(content: &Content) {
    let json = serde_json::to_value(content).expect("serialize content");
    let mut ids = Vec::new();
    collect_ids(&json, &mut ids);
    assert!(!ids.is_empty());
    for id in &ids {
        assert!(
            is_valid_id(id),
            "id {id:?} does not satisfy the content id grammar"
        );
    }
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "ids must be unique: {ids:?}");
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

fn fixture_path(flavor: &str, file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors")
        .join(flavor)
        .join(file)
}

// ---------------------------------------------------------------------------
// Sections, paragraphs, inlines and metadata
// ---------------------------------------------------------------------------

#[test]
fn converts_sections_paragraphs_inlines_and_metadata() {
    let document = Document::new(
        metadata(&[
            ("id", json!("doc-1")),
            ("title", json!("Sample Document")),
            ("language", json!("en")),
            ("direction", json!("rtl")),
            ("genre", json!("mixed")),
            ("docidentifier", json!("DOC-9")),
            (
                "contributors",
                json!([
                    { "ref": "A001", "role": "author", "name": "Alice" },
                    "B002"
                ]),
            ),
            ("custom", json!({ "k": 1 })),
        ]),
        vec![Section::new()
            .with_title("Introduction")
            .with_number("1")
            .with_id("intro")
            .with_children(vec![Node::Paragraph(
                para(vec![
                    InlineRun::new("Hello "),
                    InlineRun::styled("bold", "strong"),
                    InlineRun::new(" "),
                    InlineRun::styled("italic", "em"),
                    InlineRun::new(" "),
                    InlineRun::styled("code", "monospace"),
                    InlineRun::new(" "),
                    InlineRun::styled("term", "term"),
                    InlineRun::new(" "),
                    InlineRun::styled("ident", "identifier"),
                    InlineRun::new(" "),
                    InlineRun::new("link")
                        .with_style_id("link")
                        .with_href("https://example.org"),
                    InlineRun::new("H").with_baseline_shift(BaselineShift::Sub),
                    InlineRun::new("2").with_baseline_shift(BaselineShift::Sup),
                ])
                .with_id("p1"),
            )])],
    )
    .with_preface(vec![Section::new().with_title("Foreword").with_level(1)])
    .with_bibliography(vec![Section::new()
        .with_title("Bibliography")
        .with_level(1)]);

    let content = to_content(&document).expect("converts");
    assert_eq!(content.schema, arrolio::CONTENT_SCHEMA);
    assert_eq!(content.schema_version, arrolio::SCHEMA_VERSION);

    // metadata -> Meta
    assert_eq!(content.meta.id.as_deref(), Some("doc-1"));
    assert_eq!(content.meta.title.as_deref(), Some("Sample Document"));
    assert_eq!(content.meta.lang.as_deref(), Some("en"));
    assert_eq!(content.meta.direction, Some(Direction::Rtl));
    assert_eq!(content.meta.genre, Some(Genre::Mixed));
    let contributors = content.meta.contributors.as_ref().expect("contributors");
    assert_eq!(contributors.len(), 2);
    assert_eq!(contributors[0].reference, "A001");
    assert_eq!(contributors[0].role.as_deref(), Some("author"));
    assert_eq!(contributors[0].extra.get("name"), Some(&json!("Alice")));
    assert_eq!(contributors[1].reference, "B002");
    assert_eq!(
        content.meta.extra.get("docidentifier"),
        Some(&json!("DOC-9"))
    );
    assert_eq!(content.meta.extra.get("custom"), Some(&json!({ "k": 1 })));
    assert!(!content.meta.extra.contains_key("title"));
    assert!(!content.meta.extra.contains_key("id"));

    // preface, body, bibliography order
    assert_eq!(content.body.len(), 3);
    let Block::Section(preface) = &content.body[0] else {
        panic!("expected preface section");
    };
    assert_eq!(text_inlines(&preface.title), "Foreword");
    let Block::Section(intro) = &content.body[1] else {
        panic!("expected body section");
    };
    assert_eq!(intro.id, "intro");
    assert_eq!(intro.level, 1);
    assert_eq!(intro.label.as_deref(), Some("1"));
    assert_eq!(intro.index, Some(1));
    assert_eq!(text_inlines(&intro.title), "Introduction");
    let Block::Section(bibliography) = &content.body[2] else {
        panic!("expected bibliography section");
    };
    assert_eq!(text_inlines(&bibliography.title), "Bibliography");

    // paragraph inlines
    let Block::Para(paragraph) = &intro.blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(paragraph.id, "p1");
    assert_eq!(paragraph.inlines.len(), 14);
    assert!(matches!(&paragraph.inlines[0], Inline::Text(text) if text.text == "Hello "));
    let Inline::Span(strong) = &paragraph.inlines[1] else {
        panic!("expected strong span");
    };
    assert_eq!(strong.role, "strong");
    assert!(matches!(&strong.inlines[0], Inline::Text(text) if text.text == "bold"));
    let Inline::Span(em) = &paragraph.inlines[3] else {
        panic!("expected em span");
    };
    assert_eq!(em.role, "em");
    let Inline::Span(mono) = &paragraph.inlines[5] else {
        panic!("expected monospace span");
    };
    assert_eq!(mono.role, "monospace");
    let Inline::Span(term) = &paragraph.inlines[7] else {
        panic!("expected term span");
    };
    assert_eq!(term.role, "term");
    let Inline::Span(identifier) = &paragraph.inlines[9] else {
        panic!("expected identifier span");
    };
    assert_eq!(identifier.role, "identifier");
    let Inline::Link(link) = &paragraph.inlines[11] else {
        panic!("expected link");
    };
    assert_eq!(link.target, "https://example.org");
    assert_eq!(text_inlines(&link.inlines), "link");
    let Inline::Span(sub) = &paragraph.inlines[12] else {
        panic!("expected sub span");
    };
    assert_eq!(sub.role, "sub");
    assert_eq!(text_inlines(&sub.inlines), "H");
    let Inline::Span(sup) = &paragraph.inlines[13] else {
        panic!("expected sup span");
    };
    assert_eq!(sup.role, "sup");
    assert_eq!(text_inlines(&sup.inlines), "2");

    assert_schema_valid(&content);
    assert_valid_unique_ids(&content);
}

#[test]
fn subscript_and_superscript_styles_do_not_double_wrap() {
    let document = Document::new(
        Metadata::new(),
        vec![Section::new()
            .with_title("S")
            .with_children(vec![Node::Paragraph(para(vec![
                InlineRun::new("x")
                    .with_style_id("subscript")
                    .with_baseline_shift(BaselineShift::Sub),
                InlineRun::new("y")
                    .with_style_id("superscript")
                    .with_baseline_shift(BaselineShift::Sup),
            ]))])],
    );
    let content = to_content(&document).expect("converts");
    let Block::Section(section) = &content.body[0] else {
        panic!("expected section");
    };
    let Block::Para(paragraph) = &section.blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(paragraph.inlines.len(), 2);
    let Inline::Span(sub) = &paragraph.inlines[0] else {
        panic!("expected sub span");
    };
    assert_eq!(sub.role, "sub");
    assert!(matches!(&sub.inlines[0], Inline::Text(text) if text.text == "x"));
    let Inline::Span(sup) = &paragraph.inlines[1] else {
        panic!("expected sup span");
    };
    assert_eq!(sup.role, "sup");
    assert_schema_valid(&content);
}

// ---------------------------------------------------------------------------
// Lists, tables, notes, examples, terms, figures, formulas, constructs
// ---------------------------------------------------------------------------

#[test]
fn maps_block_kinds_to_schema_blocks() {
    let table = Table::new(
        vec![TableRow::new(vec![
            TableCell::from_text("Head").with_style_id("table_header_cell"),
            TableCell::from_text("Head 2"),
        ])],
        vec![TableRow::new(vec![TableCell::new(vec![Node::Paragraph(
            para(vec![InlineRun::new("Body")]),
        )])
        .with_colspan(2)
        .with_rowspan(3)])],
    )
    .with_id("tbl-1")
    .with_caption(Paragraph::new(vec![InlineRun::new("Table caption")]))
    .with_footnotes(vec![Footnote::new(
        "t",
        vec![Node::Paragraph(para(vec![InlineRun::new(
            "Table footnote body",
        )]))],
    )
    .with_id("tfn-1")]);

    let term = TermEntry::new()
        .with_id("term-1")
        .with_number("3")
        .with_preferred(Paragraph::new(vec![InlineRun::styled("load cell", "term")]))
        .with_definition(vec![Node::Paragraph(para(vec![InlineRun::new(
            "A transducer",
        )]))])
        .with_source(Paragraph::new(vec![InlineRun::new("ISO 123")]).with_style_id("bibitem"));

    let figure = FigureGroup::new()
        .with_id("fig-1")
        .with_image(
            Image::new("assets/fig.png")
                .with_alt("A figure")
                .with_width(10.0)
                .with_height(20.0),
        )
        .with_caption(Paragraph::new(vec![InlineRun::new("Figure caption")]));

    let svg_figure = FigureGroup::new().with_id("fig-svg").with_image(Image::new(
        "inline-svg:<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
    ));

    let ordered_list = List::new(vec![
        ListItem::from_node(Node::Paragraph(para(vec![InlineRun::new("first")]))),
        ListItem::from_node(Node::Paragraph(para(vec![InlineRun::new("second")]))),
    ])
    .with_kind("ordered")
    .with_id("list-1");

    let definition_list = List::new(vec![ListItem::new(vec![Node::Paragraph(para(vec![
        InlineRun::new("term body"),
    ]))])
    .with_marker("Term")])
    .with_kind("definition")
    .with_id("list-def");

    let note = Note::new(vec![Node::Paragraph(para(vec![InlineRun::new(
        "Note body",
    )]))])
    .with_label("Note 1")
    .with_id("note-1");
    let example = Example::new(vec![Node::Paragraph(para(vec![InlineRun::new(
        "Example body",
    )]))])
    .with_label("Example 1")
    .with_id("example-1");

    let section = Section::new()
        .with_id("blocks")
        .with_title("Blocks")
        .with_children(vec![
            Node::List(ordered_list),
            Node::List(definition_list),
            Node::Table(table),
            Node::Note(note),
            Node::Example(example),
            Node::TermEntry(term),
            Node::FigureGroup(figure),
            Node::FigureGroup(svg_figure),
            Node::Formula(Formula::new("<math><mi>x</mi></math>", "x")),
            Node::Preformatted(Preformatted::new(["line one", "line two"]).with_language("rust")),
            Node::PageBreak(PageBreak::new().with_id("pb-1")),
            Node::IndexEntry(IndexEntry::new("term", [3, 1, 3]).with_see_also(["other"])),
            Node::FormField(FormField::new("text", "field-1", 1, 1.0, 2.0, 30.0, 10.0)),
            Node::BibliographyItem(
                BibliographyItem::new(Paragraph::new(vec![InlineRun::new("Formatted ref")]))
                    .with_tag("[1]")
                    .with_id("bib-1"),
            ),
            Node::Heading(
                Heading::new(2, "Sub heading")
                    .with_number("1.2")
                    .with_id("h-1"),
            ),
            Node::Hyperlink(Hyperlink::new(
                vec![InlineRun::new("link text")],
                "https://example.org",
            )),
            Node::Image(Image::new("assets/top.png").with_id("img-1")),
            Node::Text("bare text".to_string()),
        ]);

    let document = Document::new(Metadata::new(), vec![section]);
    let content = to_content(&document).expect("converts");
    assert_schema_valid(&content);
    assert_valid_unique_ids(&content);

    let Block::Section(section_block) = &content.body[0] else {
        panic!("expected section");
    };
    let blocks = &section_block.blocks;

    // ordered list
    let Block::List(ordered) = &blocks[0] else {
        panic!("expected ordered list");
    };
    assert_eq!(ordered.id, "list-1");
    assert_eq!(ordered.ordered, Some(true));
    assert_eq!(ordered.items.len(), 2);
    assert_eq!(ordered.items.len(), 2);
    let first_item_blocks = ordered.items[0].blocks.as_ref().expect("blocks");
    let Block::Para(first_item_para) = &first_item_blocks[0] else {
        panic!("expected item paragraph");
    };
    assert_eq!(text_inlines(&first_item_para.inlines), "first");

    // definition list with marker
    let Block::List(definition) = &blocks[1] else {
        panic!("expected definition list");
    };
    assert_eq!(definition.ordered, Some(false));
    let item_blocks = definition.items[0].blocks.as_ref().expect("blocks");
    assert_eq!(item_blocks.len(), 2);
    let Block::Para(marker_para) = &item_blocks[0] else {
        panic!("expected marker paragraph");
    };
    assert_eq!(text_inlines(&marker_para.inlines), "Term");
    let Block::Para(body_para) = &item_blocks[1] else {
        panic!("expected body paragraph");
    };
    assert_eq!(text_inlines(&body_para.inlines), "term body");

    // table + caption + table footnote
    let Block::Para(caption) = &blocks[2] else {
        panic!("expected table caption paragraph");
    };
    assert_eq!(text_inlines(&caption.inlines), "Table caption");
    let Block::Table(table_block) = &blocks[3] else {
        panic!("expected table");
    };
    assert_eq!(table_block.id, "tbl-1");
    assert_eq!(table_block.header_rows, Some(1));
    assert_eq!(table_block.rows.len(), 2);
    assert_eq!(table_block.rows[0].cells.len(), 2);
    let body_cell = &table_block.rows[1].cells[0];
    assert_eq!(body_cell.colspan, Some(2));
    assert_eq!(body_cell.rowspan, Some(3));
    let cell_blocks = body_cell.blocks.as_ref().expect("cell blocks");
    let Block::Para(cell_para) = &cell_blocks[0] else {
        panic!("expected cell paragraph");
    };
    assert_eq!(text_inlines(&cell_para.inlines), "Body");
    let Block::Note(table_note) = &blocks[4] else {
        panic!("expected table footnote note");
    };
    assert_eq!(table_note.id, "tfn-1");
    let Block::Para(table_note_para) = &table_note.blocks[0] else {
        panic!("expected table footnote paragraph");
    };
    assert_eq!(
        text_inlines(&table_note_para.inlines),
        "Table footnote body"
    );

    // note with label
    let Block::Note(note_block) = &blocks[5] else {
        panic!("expected note");
    };
    assert_eq!(note_block.id, "note-1");
    assert_eq!(note_block.blocks.len(), 2);
    let Block::Para(note_label) = &note_block.blocks[0] else {
        panic!("expected note label paragraph");
    };
    assert_eq!(text_inlines(&note_label.inlines), "Note 1");
    let Block::Para(note_body) = &note_block.blocks[1] else {
        panic!("expected note body paragraph");
    };
    assert_eq!(text_inlines(&note_body.inlines), "Note body");

    // example with label
    let Block::Example(example_block) = &blocks[6] else {
        panic!("expected example");
    };
    assert_eq!(example_block.id, "example-1");
    assert_eq!(example_block.blocks.len(), 2);

    // term -> definition
    let Block::Definition(definition_block) = &blocks[7] else {
        panic!("expected definition");
    };
    assert_eq!(definition_block.id, "term-1");
    assert_eq!(text_inlines(&definition_block.term), "3 load cell");
    assert_eq!(definition_block.blocks.len(), 2);
    let Block::Para(definition_body) = &definition_block.blocks[0] else {
        panic!("expected definition paragraph");
    };
    assert_eq!(text_inlines(&definition_body.inlines), "A transducer");
    let Block::Para(source) = &definition_block.blocks[1] else {
        panic!("expected source paragraph");
    };
    assert_eq!(text_inlines(&source.inlines), "ISO 123");

    // figure with image caption
    let Block::Figure(figure_block) = &blocks[8] else {
        panic!("expected figure");
    };
    assert_eq!(figure_block.id, "fig-1");
    match &figure_block.content {
        FigureContent::Image(image) => {
            assert_eq!(image.resource, "assets/fig.png");
            assert_eq!(image.alt.as_deref(), Some("A figure"));
            assert_eq!(image.width, Some(10.0));
            assert_eq!(image.height, Some(20.0));
        }
        other => panic!("expected image content, got {other:?}"),
    }
    assert_eq!(
        text_inlines(figure_block.caption.as_deref().expect("caption")),
        "Figure caption"
    );

    // svg figure -> drawing
    let Block::Figure(svg_block) = &blocks[9] else {
        panic!("expected svg figure");
    };
    assert!(
        matches!(&svg_block.content, FigureContent::Drawing { drawing } if drawing.starts_with("<svg"))
    );

    let Block::Formula(formula) = &blocks[10] else {
        panic!("expected formula");
    };
    assert_eq!(formula.mathml, "<math><mi>x</mi></math>");

    let Block::TextBlock(text_block) = &blocks[11] else {
        panic!("expected text block");
    };
    assert_eq!(text_inlines(&text_block.inlines), "line one\nline two");
    let Inline::Span(language) = &text_block.inlines[0] else {
        panic!("expected language span");
    };
    assert_eq!(language.role, "language-rust");

    let Block::Construct(page_break) = &blocks[12] else {
        panic!("expected page break construct");
    };
    assert_eq!(page_break.id, "pb-1");
    assert_eq!(page_break.role, "page_break");

    let Block::Construct(index_entry) = &blocks[13] else {
        panic!("expected index entry construct");
    };
    assert_eq!(index_entry.role, "index_entry");
    let index_data = index_entry.data.as_ref().expect("index data");
    assert_eq!(index_data.get("term"), Some(&json!("term")));
    assert_eq!(index_data.get("page_numbers"), Some(&json!([1, 3])));
    assert_eq!(index_data.get("see_also"), Some(&json!(["other"])));

    let Block::Construct(form_field) = &blocks[14] else {
        panic!("expected form field construct");
    };
    assert_eq!(form_field.role, "form_field");
    let form_data = form_field.data.as_ref().expect("form data");
    assert_eq!(form_data.get("field_type"), Some(&json!("text")));
    assert_eq!(form_data.get("name"), Some(&json!("field-1")));
    assert_eq!(form_data.get("page_number"), Some(&json!(1)));

    let Block::Construct(bibitem) = &blocks[15] else {
        panic!("expected bibliography item construct");
    };
    assert_eq!(bibitem.id, "bib-1");
    assert_eq!(bibitem.role, "bibliography_item");
    let bib_data = bibitem.data.as_ref().expect("bib data");
    assert_eq!(bib_data.get("tag"), Some(&json!("[1]")));
    assert_eq!(bib_data.get("text"), Some(&json!("Formatted ref")));

    // heading -> empty section
    let Block::Section(heading) = &blocks[16] else {
        panic!("expected heading section");
    };
    assert_eq!(heading.id, "h-1");
    assert_eq!(heading.level, 2);
    assert_eq!(heading.label.as_deref(), Some("1.2"));
    assert_eq!(heading.index, Some(2));
    assert_eq!(text_inlines(&heading.title), "Sub heading");
    assert!(heading.blocks.is_empty());

    // hyperlink -> paragraph with link
    let Block::Para(hyperlink_para) = &blocks[17] else {
        panic!("expected hyperlink paragraph");
    };
    let Inline::Link(link) = &hyperlink_para.inlines[0] else {
        panic!("expected link inline");
    };
    assert_eq!(link.target, "https://example.org");
    assert_eq!(text_inlines(&link.inlines), "link text");

    // image -> figure
    let Block::Figure(image_figure) = &blocks[18] else {
        panic!("expected image figure");
    };
    assert_eq!(image_figure.id, "img-1");
    assert!(matches!(
        &image_figure.content,
        FigureContent::Image(image) if image.resource == "assets/top.png"
    ));

    // bare text -> paragraph
    let Block::Para(bare) = &blocks[19] else {
        panic!("expected bare text paragraph");
    };
    assert_eq!(text_inlines(&bare.inlines), "bare text");
}

#[test]
fn maps_caption_only_figure_group_to_paragraph() {
    let group = FigureGroup::new()
        .with_id("cap-1")
        .with_caption(Paragraph::new(vec![InlineRun::new("Only caption")]));
    let document = Document::new(
        Metadata::new(),
        vec![Section::new()
            .with_title("S")
            .with_children(vec![Node::FigureGroup(group)])],
    );
    let content = to_content(&document).expect("converts");
    let Block::Section(section) = &content.body[0] else {
        panic!("expected section");
    };
    let Block::Para(paragraph) = &section.blocks[0] else {
        panic!("expected caption paragraph");
    };
    assert_eq!(paragraph.id, "cap-1");
    assert_eq!(text_inlines(&paragraph.inlines), "Only caption");
    assert_schema_valid(&content);
}

// ---------------------------------------------------------------------------
// Footnotes
// ---------------------------------------------------------------------------

#[test]
fn maps_document_footnotes_and_note_refs() {
    let document = Document::new(
        Metadata::new(),
        vec![Section::new().with_title("Body").with_children(vec![
            Node::Paragraph(
                para(vec![
                    InlineRun::new("See "),
                    InlineRun::new("fn1").with_baseline_shift(BaselineShift::Sup),
                    InlineRun::new("."),
                ])
                .with_id("p1")
                .with_footnote_refs(vec!["fn1".to_string()]),
            ),
            Node::Paragraph(
                para(vec![InlineRun::new("Unresolved ref")])
                    .with_id("p2")
                    .with_footnote_refs(vec!["missing".to_string()]),
            ),
        ])],
    )
    .with_footnotes(vec![Footnote::new(
        "1",
        vec![Node::Paragraph(para(vec![InlineRun::new("Note body")]))],
    )
    .with_id("fn1")]);

    let content = to_content(&document).expect("converts");
    assert_schema_valid(&content);
    assert_valid_unique_ids(&content);

    let Block::Section(section) = &content.body[0] else {
        panic!("expected section");
    };
    let Block::Para(first) = &section.blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(first.inlines.len(), 3);
    assert!(matches!(&first.inlines[0], Inline::Text(text) if text.text == "See "));
    let Inline::NoteRef(note_ref) = &first.inlines[1] else {
        panic!("expected note ref replacing superscript marker");
    };
    assert_eq!(note_ref.annotation_id, "fn1");
    // trailing period preserved after the replaced marker
    assert!(matches!(&first.inlines[2], Inline::Text(text) if text.text == "."));

    // unresolved ref appends a deterministic NoteRef
    let Block::Para(second) = &section.blocks[1] else {
        panic!("expected paragraph");
    };
    assert!(second
        .inlines
        .iter()
        .any(|inline| matches!(inline, Inline::NoteRef(_))));

    // document footnote appended as trailing Block::Note
    let Block::Note(note) = content.body.last().expect("body last") else {
        panic!("expected trailing footnote note");
    };
    assert_eq!(note.id, "fn1");
    let Block::Para(note_para) = &note.blocks[0] else {
        panic!("expected footnote paragraph");
    };
    assert_eq!(text_inlines(&note_para.inlines), "Note body");
}

#[test]
fn resolves_footnote_refs_by_marker_and_appends_note_ref() {
    // Footnote without an id; the paragraph refers to it by marker.
    let document = Document::new(
        Metadata::new(),
        vec![Section::new()
            .with_title("Body")
            .with_children(vec![Node::Paragraph(
                para(vec![InlineRun::new("Text")]).with_footnote_refs(vec!["2".to_string()]),
            )])],
    )
    .with_footnotes(vec![Footnote::new(
        "2",
        vec![Node::Paragraph(para(vec![InlineRun::new("Marker body")]))],
    )]);

    let content = to_content(&document).expect("converts");
    assert_schema_valid(&content);
    let Block::Section(section) = &content.body[0] else {
        panic!("expected section");
    };
    let Block::Para(paragraph) = &section.blocks[0] else {
        panic!("expected paragraph");
    };
    let note_ref = paragraph
        .inlines
        .iter()
        .find_map(|inline| match inline {
            Inline::NoteRef(note_ref) => Some(note_ref),
            _ => None,
        })
        .expect("note ref");
    let Block::Note(note) = content.body.last().expect("trailing note") else {
        panic!("expected note");
    };
    assert_eq!(note_ref.annotation_id, note.id);
}

// ---------------------------------------------------------------------------
// Annotations and layers
// ---------------------------------------------------------------------------

fn ann_layer() -> AnnotationLayer {
    AnnotationLayer {
        id: "layer-1".to_string(),
        title: "Layer One".to_string(),
        contributor: Some("A001".to_string()),
        role: Some(AnnotationRole::Annotator),
        dynasty: Some("Tang".to_string()),
        era: None,
        era_year: None,
        iso: None,
        nature: Some(AnnotationNature::Commentary),
    }
}

fn empty_annotation(id: &str, target: AnnotationTarget, kind: &str) -> RtAnnotation {
    RtAnnotation {
        id: id.to_string(),
        target,
        kind: kind.to_string(),
        params: BTreeMap::new(),
        headword: None,
        payload: None,
        value: None,
        layer: None,
        order: None,
        display_order: None,
        contributor: None,
    }
}

#[test]
fn maps_annotations_and_layers() {
    let mut params = BTreeMap::new();
    params.insert("lang".to_string(), json!("zh"));
    params.insert("n".to_string(), json!(2));
    params.insert("nested".to_string(), json!({"a": 1}));
    params.insert("empty".to_string(), json!(null));

    let first = RtAnnotation::new("ann-1", AnnotationTarget::from("{1}"), "pron")
        .expect("annotation")
        .with_params(params)
        .with_headword("字")
        .with_payload("chuang")
        .with_value("值")
        .with_layer("layer-1")
        .with_order(2)
        .with_display_order(5)
        .with_contributor("A001");

    let second = RtAnnotation::new(
        "ann-2",
        AnnotationTarget::try_from(json!({ "node": "p-1", "offset_range": [0, 2] }))
            .expect("target"),
        "meaning",
    )
    .expect("annotation")
    .with_headword(json!(["甲", {"text": "乙", "style_id": "strong"}]))
    .with_payload(json!({"resource": "img.png", "alt": "glyph"}))
    .with_value(json!([{"type": "text", "text": "v"}]))
    .with_layer("unlisted-layer")
    .with_contributor("C 1");

    let title_ann = RtAnnotation::new("ann-3", AnnotationTarget::from("@title"), "commentary")
        .expect("annotation")
        .with_payload(json!({"text": "p", "inlines": [{"text": "i"}]}));

    let verse_ann = RtAnnotation::new("ann-4", AnnotationTarget::from("@verse:2:1-3"), "meaning")
        .expect("annotation");
    let quote_ann = RtAnnotation::new("ann-5", AnnotationTarget::from("[明月]"), "allusion")
        .expect("annotation");
    let at_quote_ann =
        RtAnnotation::new("ann-6", AnnotationTarget::from("@[明]"), "pron").expect("annotation");
    let v_whole =
        RtAnnotation::new("ann-7", AnnotationTarget::from("@v:4"), "meaning").expect("annotation");
    let marker_map = RtAnnotation::new(
        "ann-8",
        AnnotationTarget::try_from(json!({"type": "marker", "markerId": 3})).expect("target"),
        "meaning",
    )
    .expect("annotation");

    // A runtime Annotation node in the block tree is collected, not emitted.
    let node_ann =
        RtAnnotation::new("ann-9", AnnotationTarget::from("@full"), "notes").expect("annotation");

    let document = Document::new(
        Metadata::new(),
        vec![Section::new().with_title("Body").with_children(vec![
            Node::Paragraph(para(vec![InlineRun::new("Body text")])),
            Node::Annotation(node_ann),
        ])],
    )
    .with_annotation_layers(vec![ann_layer()])
    .with_annotations(vec![
        first,
        second,
        title_ann,
        verse_ann,
        quote_ann,
        at_quote_ann,
        v_whole,
        marker_map,
    ]);

    let content = to_content(&document).expect("converts");
    assert_schema_valid(&content);
    assert_valid_unique_ids(&content);

    let layers = content.annotation_layers.as_ref().expect("layers");
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].id, "layer-1");
    assert_eq!(layers[0].title, "Layer One");
    assert_eq!(layers[0].contributor.as_deref(), Some("A001"));
    assert_eq!(layers[0].role, Some(AnnotationRole::Annotator));
    assert_eq!(layers[0].dynasty.as_deref(), Some("Tang"));
    assert_eq!(layers[0].nature, Some(AnnotationNature::Commentary));

    let annotations = content.annotations.as_ref().expect("annotations");
    assert_eq!(annotations.len(), 9);
    assert_eq!(annotations[0].id, "ann-1");
    assert_eq!(annotations[0].kind, "pron");
    assert_eq!(annotations[0].target, Target::Marker { marker_id: 1 });
    let params = annotations[0].params.as_ref().expect("params");
    assert_eq!(params.get("lang").map(String::as_str), Some("zh"));
    assert_eq!(params.get("n").map(String::as_str), Some("2"));
    assert_eq!(params.get("nested").map(String::as_str), Some("{\"a\":1}"));
    assert!(!params.contains_key("empty"));
    assert_eq!(
        annotations[0].headword,
        Some(Headword::Text("字".to_string()))
    );
    assert_eq!(
        annotations[0].payload,
        Some(Payload::Text("chuang".to_string()))
    );
    assert_eq!(
        annotations[0].value,
        Some(ValueOrInlines::Text("值".to_string()))
    );
    assert_eq!(annotations[0].layer.as_deref(), Some("layer-1"));
    assert_eq!(annotations[0].order, Some(2));
    assert_eq!(annotations[0].display_order, Some(5));
    assert_eq!(annotations[0].contributor.as_deref(), Some("A001"));

    assert_eq!(
        annotations[1].target,
        Target::CharRange {
            node: "p-1".to_string(),
            start: 0,
            end: 2,
            marker_id: None,
        }
    );
    match annotations[1].headword.as_ref().expect("headword") {
        Headword::Inlines(inlines) => {
            assert_eq!(inlines.len(), 2);
            assert!(matches!(&inlines[1], Inline::Span(span) if span.role == "strong"));
        }
        other => panic!("expected inline headword, got {other:?}"),
    }
    match annotations[1].payload.as_ref().expect("payload") {
        Payload::Image(image) => {
            assert_eq!(image.resource, "img.png");
            assert_eq!(image.alt.as_deref(), Some("glyph"));
        }
        other => panic!("expected image payload, got {other:?}"),
    }
    match annotations[1].value.as_ref().expect("value") {
        ValueOrInlines::Inlines(inlines) => {
            assert_eq!(text_inlines(inlines), "v");
        }
        other => panic!("expected inline value, got {other:?}"),
    }
    assert_eq!(annotations[1].layer.as_deref(), Some("unlisted-layer"));
    let contributor = annotations[1].contributor.as_deref().expect("contributor");
    assert!(
        contributor.starts_with("C-1-"),
        "contributor: {contributor}"
    );

    assert_eq!(
        annotations[2].target,
        Target::NodeRef {
            target: arrolio::content::NodeRefTarget::Title
        }
    );
    assert_eq!(annotations[2].payload, Some(Payload::Text("p".to_string())));
    assert_eq!(
        annotations[3].target,
        Target::VerseRange {
            line: 2,
            char: Some(1),
            end: Some(3),
            whole: None,
        }
    );
    assert_eq!(
        annotations[4].target,
        Target::TextQuote {
            quote: "明月".to_string(),
            verse_hint: None,
        }
    );
    assert_eq!(
        annotations[5].target,
        Target::TextQuote {
            quote: "明".to_string(),
            verse_hint: None,
        }
    );
    assert_eq!(
        annotations[6].target,
        Target::VerseRange {
            line: 4,
            char: None,
            end: None,
            whole: Some(true),
        }
    );
    assert_eq!(annotations[7].target, Target::Marker { marker_id: 3 });

    // Node::Annotation collected after document annotations; no block emitted.
    assert_eq!(annotations[8].id, "ann-9");
    assert_eq!(
        annotations[8].target,
        Target::NodeRef {
            target: arrolio::content::NodeRefTarget::Full
        }
    );
    let Block::Section(section) = &content.body[0] else {
        panic!("expected section");
    };
    assert_eq!(section.blocks.len(), 1);
}

#[test]
fn annotation_target_maps_parse_typed_and_flat_shapes() {
    let cases = vec![
        (
            json!({"type": "verse", "line": 1, "char": 2, "end": 3}),
            Target::VerseRange {
                line: 1,
                char: Some(2),
                end: Some(3),
                whole: None,
            },
        ),
        (
            json!({"type": "verse-all", "line": 5}),
            Target::VerseRange {
                line: 5,
                char: None,
                end: None,
                whole: Some(true),
            },
        ),
        (
            json!({"type": "text", "quote": "甲", "verseHint": 2}),
            Target::TextQuote {
                quote: "甲".to_string(),
                verse_hint: Some(2),
            },
        ),
        (
            json!({"type": "full"}),
            Target::NodeRef {
                target: arrolio::content::NodeRefTarget::Full,
            },
        ),
        (
            json!({"type": "char_range", "node": "n-1", "start": 1, "end": 4, "marker_id": 7}),
            Target::CharRange {
                node: "n-1".to_string(),
                start: 1,
                end: 4,
                marker_id: Some(7),
            },
        ),
        (json!({"marker_id": 9}), Target::Marker { marker_id: 9 }),
        (
            json!({"line": 3, "char": 0, "end": 2}),
            Target::VerseRange {
                line: 3,
                char: Some(0),
                end: Some(2),
                whole: None,
            },
        ),
        (
            json!({"quote": "乙"}),
            Target::TextQuote {
                quote: "乙".to_string(),
                verse_hint: None,
            },
        ),
        (
            json!({"node": "p-1", "start": 1, "end": 2}),
            Target::CharRange {
                node: "p-1".to_string(),
                start: 1,
                end: 2,
                marker_id: None,
            },
        ),
    ];
    let annotations: Vec<RtAnnotation> = cases
        .iter()
        .enumerate()
        .map(|(index, (target, _))| {
            RtAnnotation::new(
                format!("a-{index}"),
                AnnotationTarget::try_from(target.clone()).expect("target"),
                "meaning",
            )
            .expect("annotation")
        })
        .collect();
    let document = Document::default().with_annotations(annotations);
    let content = to_content(&document).expect("converts");
    assert_schema_valid(&content);
    let converted = content.annotations.as_ref().expect("annotations");
    for (index, (_, expected)) in cases.iter().enumerate() {
        assert_eq!(&converted[index].target, expected, "case {index}");
    }
}

#[test]
fn annotation_errors_are_typed() {
    let bad_target =
        RtAnnotation::new("a", AnnotationTarget::from("not a target"), "pron").expect("annotation");
    let error = to_content(&Document::default().with_annotations(vec![bad_target]))
        .expect_err("unsupported target must error");
    assert!(error.to_string().contains("unsupported annotation target"));

    let zero_marker =
        RtAnnotation::new("a", AnnotationTarget::from("{0}"), "pron").expect("annotation");
    let error = to_content(&Document::default().with_annotations(vec![zero_marker]))
        .expect_err("zero marker must error");
    assert!(error.to_string().contains("positive marker id"));

    let bad_kind = empty_annotation("a", AnnotationTarget::from("{1}"), "");
    let error = to_content(&Document::default().with_annotations(vec![bad_kind]))
        .expect_err("empty kind must error");
    assert!(error.to_string().contains("kind"));

    let bad_id = empty_annotation("", AnnotationTarget::from("{1}"), "pron");
    let error = to_content(&Document::default().with_annotations(vec![bad_id]))
        .expect_err("empty id must error");
    assert!(error.to_string().contains("id"));

    let bad_payload = RtAnnotation::new("a", AnnotationTarget::from("{1}"), "pron")
        .expect("annotation")
        .with_payload(json!({"unexpected": true}));
    let error = to_content(&Document::default().with_annotations(vec![bad_payload]))
        .expect_err("malformed payload must error");
    assert!(error.to_string().contains("payload"));

    let bad_map_target = RtAnnotation::new(
        "a",
        AnnotationTarget::try_from(json!({"type": "unknown"})).expect("target"),
        "pron",
    )
    .expect("annotation");
    let error = to_content(&Document::default().with_annotations(vec![bad_map_target]))
        .expect_err("unknown target type must error");
    assert!(error
        .to_string()
        .contains("unsupported annotation target type"));
}

#[test]
fn malformed_metadata_is_a_typed_error() {
    let doc = Document::new(metadata(&[("direction", json!("sideways"))]), Vec::new());
    assert!(to_content(&doc).is_err());

    let doc = Document::new(metadata(&[("genre", json!("epic"))]), Vec::new());
    assert!(to_content(&doc).is_err());

    let doc = Document::new(
        metadata(&[("contributors", json!("not-a-list"))]),
        Vec::new(),
    );
    assert!(to_content(&doc).is_err());

    let doc = Document::new(
        metadata(&[("contributors", json!([{"role": "author"}]))]),
        Vec::new(),
    );
    assert!(to_content(&doc).is_err());
}

// ---------------------------------------------------------------------------
// Determinism and ids
// ---------------------------------------------------------------------------

#[test]
fn ids_are_sanitized_deduplicated_and_deterministic() {
    let document = Document::new(
        Metadata::new(),
        vec![
            Section::new().with_title("Generated"),
            Section::new().with_title("Dup one").with_id("dup"),
            Section::new().with_title("Dup two").with_id("dup"),
            Section::new().with_title("Leading digit").with_id("1bad"),
            Section::new()
                .with_title("Spaced")
                .with_id("a b")
                .with_children(vec![
                    Node::Paragraph(para(vec![InlineRun::new("no id")])),
                    Node::Paragraph(para(vec![InlineRun::new("has id")]).with_id("p-custom")),
                ]),
        ],
    );
    let first = to_content(&document).expect("converts");
    assert_schema_valid(&first);
    assert_valid_unique_ids(&first);

    let sections: Vec<&arrolio::content::Section> = first
        .body
        .iter()
        .map(|block| match block {
            Block::Section(section) => section,
            other => panic!("expected section, got {other:?}"),
        })
        .collect();
    assert_eq!(sections[0].id, "sec-1");
    assert_eq!(sections[1].id, "dup");
    assert_eq!(sections[2].id, "dup-2");
    assert_eq!(sections[3].id, "sec-2");
    assert!(sections[4].id.starts_with("a-b-"));
    assert!(is_valid_id(&sections[4].id));
    let Block::Para(generated_para) = &sections[4].blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(generated_para.id, "para-1");
    let Block::Para(custom_para) = &sections[4].blocks[1] else {
        panic!("expected paragraph");
    };
    assert_eq!(custom_para.id, "p-custom");

    // Deterministic: same input -> byte-identical JSON.
    let second = to_content(&document).expect("converts again");
    assert_eq!(
        serde_json::to_string(&first).expect("json"),
        serde_json::to_string(&second).expect("json")
    );
    assert_eq!(first, second);
}

// ---------------------------------------------------------------------------
// End to end: GenericAdapter -> content_model -> Content -> HTML
// ---------------------------------------------------------------------------

#[test]
fn generic_adapter_sample_flavor_bridges_to_schema_content_and_html() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <root>
          <bibdata>
            <docidentifier>DOC-1</docidentifier>
            <title type="main">Sample Doc</title>
            <language current="true">en</language>
          </bibdata>
          <sections>
            <clause id="c1">
              <fmt-title depth="1"><semx element="autonum">1</semx><tab/><semx element="title">Introduction</semx></fmt-title>
              <p id="p1">Hello <strong>world</strong> and <em>friends</em><fn id="fn1">1</fn>.</p>
              <ul>
                <li><p>Item one</p></li>
                <li><p>Item two</p></li>
              </ul>
              <table id="t1">
                <thead><tr><th>Head</th></tr></thead>
                <tbody><tr><td>Cell</td></tr></tbody>
              </table>
              <note id="n1"><fmt-name>Note 1</fmt-name><p>Note body.</p></note>
              <term id="term1">
                <fmt-name>1</fmt-name>
                <fmt-preferred>Term</fmt-preferred>
                <fmt-definition><p>Term definition.</p></fmt-definition>
              </term>
              <figure id="f1">
                <image src="assets/fig.png" alt="Alt text"/>
                <fmt-name>Figure caption</fmt-name>
              </figure>
            </clause>
          </sections>
          <fmt-footnote-container id="fn1">
            <fmt-fn-body><p>Footnote body.</p></fmt-fn-body>
          </fmt-footnote-container>
        </root>"#;

    let document = adapter.convert(xml).expect("converts XML");
    let content = arrolio::content_model::to_content(&document).expect("bridges to Content");
    assert_schema_valid(&content);
    assert_valid_unique_ids(&content);

    assert_eq!(content.meta.id.as_deref(), Some("DOC-1"));
    assert_eq!(content.meta.title.as_deref(), Some("Sample Doc"));
    assert_eq!(content.meta.lang.as_deref(), Some("en"));

    let Block::Section(section) = &content.body[0] else {
        panic!("expected section");
    };
    assert_eq!(section.id, "c1");
    assert_eq!(section.label.as_deref(), Some("1"));
    assert_eq!(text_inlines(&section.title), "Introduction");
    assert!(section
        .blocks
        .iter()
        .any(|block| matches!(block, Block::List(_))));
    assert!(section
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Table(_))));
    assert!(section
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Note(_))));
    assert!(section
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Definition(_))));
    assert!(section
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Figure(_))));

    // Footnote ref in the paragraph is a NoteRef and the footnote a trailing Note.
    let Block::Para(paragraph) = &section.blocks[0] else {
        panic!("expected paragraph");
    };
    let note_ref = paragraph
        .inlines
        .iter()
        .find_map(|inline| match inline {
            Inline::NoteRef(note_ref) => Some(note_ref),
            _ => None,
        })
        .expect("note ref");
    let Block::Note(footnote_note) = content.body.last().expect("trailing footnote") else {
        panic!("expected trailing footnote note");
    };
    assert_eq!(note_ref.annotation_id, footnote_note.id);

    let html = render_reflowable_html(&content);
    assert!(!html.is_empty());
    assert!(html.contains("<h1>Introduction</h1>"), "html: {html}");
    assert!(html.contains("<p id=\"p1\">"), "html: {html}");
    assert!(html.contains("world"), "html: {html}");
    assert!(html.contains("class=\"strong\""), "html: {html}");
    assert!(html.contains("<ul"), "html: {html}");
    assert!(html.contains("<table"), "html: {html}");
    assert!(html.contains("Note body."), "html: {html}");
    assert!(html.contains("Footnote body."), "html: {html}");
    assert!(html.contains("class=\"noteref\""), "html: {html}");
    assert!(html.contains("Figure caption"), "html: {html}");
    assert!(html.contains("Term definition."), "html: {html}");
}

// Keep the content_model module import path exercised (both entry points
// produce the same result).
#[test]
fn content_model_free_function_and_method_agree() {
    let document = Document::new(
        Metadata::new(),
        vec![Section::new().with_title("Same").with_id("s1")],
    );
    let via_function = content_model::to_content(&document).expect("free function");
    let via_method = document.to_content().expect("method");
    let via_module = to_content(&document).expect("module function");
    assert_eq!(via_function, via_method);
    assert_eq!(via_function, via_module);
}
