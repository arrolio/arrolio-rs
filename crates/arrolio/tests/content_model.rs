use std::collections::BTreeMap;

use arrolio::content_model::{
    Annotation, AnnotationTarget, BaselineShift, BibliographyItem, Builder, Document,
    DocumentNodes, Example, FigureGroup, Footnote, FormField, Formula, Heading, Hyperlink, Image,
    IndexEntry, InlineRun, List, ListItem, ListOptions, Metadata, Node, Note, PageBreak, Paragraph,
    ParagraphOptions, Preformatted, Section, SectionOptions, Table, TableCell, TableOptions,
    TableRow, TermEntry,
};
use serde_json::{json, Value};

fn metadata(pairs: &[(&str, Value)]) -> Metadata {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect()
}

fn para(text: &str) -> Paragraph {
    Paragraph::new(vec![InlineRun::new(text)])
}

fn annotation() -> Annotation {
    Annotation::new(
        "ann-1",
        AnnotationTarget::try_from(json!({ "node": "p-1", "offset_range": [0, 2] }))
            .expect("valid target"),
        "pron",
    )
    .expect("valid annotation")
    .with_params(BTreeMap::from([("lang".to_string(), json!("zh"))]))
    .with_layer("layer-1")
}

// ---- spec/arrolio/content_spec.rb ----

#[test]
fn document_builds_via_dsl_with_nested_sections_paragraphs_and_lists() {
    let doc = Document::build(Metadata::new(), |d| {
        d.section(
            SectionOptions::new()
                .with_title("Introduction")
                .with_number("1"),
            |s| {
                s.paragraph("Hello, world.");
                s.list(vec![ListItem::new(vec![Node::from(Paragraph::new(vec![
                    InlineRun::new("first"),
                ]))])]);
            },
        );
    });
    assert_eq!(doc.sections.len(), 1);
    let intro = &doc.sections[0];
    assert_eq!(intro.title.as_deref(), Some("Introduction"));
    assert_eq!(intro.number.as_deref(), Some("1"));
    assert_eq!(intro.children.len(), 2);
    match &intro.children[0] {
        Node::Paragraph(paragraph) => assert_eq!(paragraph.text(), "Hello, world."),
        other => panic!("expected Paragraph, got {}", other.kind_name()),
    }
    assert!(matches!(intro.children[1], Node::List(_)));
}

#[test]
fn inline_run_compares_by_text_style_and_href() {
    let a = InlineRun::styled("hi", "strong");
    let b = InlineRun::styled("hi", "strong");
    assert_eq!(a, b);
    assert_ne!(a, InlineRun::styled("hi", "em"));
    assert_ne!(a, InlineRun::new("hi"));
}

#[test]
fn inline_run_defaults_and_baseline_shift_predicates() {
    let run = InlineRun::new("x");
    assert_eq!(run.style_id, "inline");
    assert_eq!(run.baseline_shift, BaselineShift::Normal);
    assert_eq!(run.font_size_scale, 1.0);
    assert!(!run.subscript());
    assert!(!run.superscript());

    let sub = run.clone().with_baseline_shift(BaselineShift::Sub);
    assert!(sub.subscript());
    assert!(!sub.superscript());

    let sup = run.with_baseline_shift(BaselineShift::Sup);
    assert!(sup.superscript());
    assert!(!sup.subscript());
}

#[test]
fn table_coerces_plain_arrays_into_row_and_cell_instances() {
    let table = Table::new(
        vec![TableRow::from_texts(["h1", "h2"])],
        vec![TableRow::from_texts(["a", "b"])],
    );
    let first_header_row: &TableRow = &table.header[0];
    let first_header_cell: &TableCell = &first_header_row.cells[0];
    assert_eq!(*first_header_cell, TableCell::from_text("h1"));
    assert_eq!(
        table.body[0]
            .cells
            .iter()
            .map(TableCell::text)
            .collect::<Vec<_>>(),
        vec!["a", "b"]
    );
}

// ---- spec/arrolio/content/annotation_spec.rb ----

#[test]
fn annotation_carries_open_kind_and_target() {
    let annotation = annotation();

    assert_eq!(annotation.id, "ann-1");
    assert_eq!(annotation.kind, "pron");
    assert_eq!(
        annotation.target,
        AnnotationTarget::try_from(json!({ "node": "p-1", "offset_range": [0, 2] })).unwrap()
    );
    assert_eq!(annotation.params.get("lang"), Some(&json!("zh")));
    assert_eq!(annotation.layer.as_deref(), Some("layer-1"));
}

#[test]
fn annotation_round_trips_unknown_kinds_unchanged() {
    let annotation = Annotation::new(
        "ann-1",
        AnnotationTarget::from("p-1"),
        "custom-scholar-kind",
    )
    .expect("valid annotation");

    assert_eq!(annotation.kind, "custom-scholar-kind");
}

#[test]
fn annotation_compares_by_value() {
    let first = annotation();
    let second = annotation();

    assert_eq!(first, second);
    assert_ne!(
        first,
        Annotation::new(
            "ann-1",
            AnnotationTarget::try_from(json!({ "node": "p-1", "offset_range": [0, 2] })).unwrap(),
            "commentary",
        )
        .expect("valid annotation")
        .with_params(BTreeMap::from([("lang".to_string(), json!("zh"))]))
        .with_layer("layer-1")
    );
}

#[test]
fn annotation_rejects_missing_id_target_or_kind() {
    let target = || AnnotationTarget::from("p-1");

    assert!(Annotation::new("", target(), "pron").is_err());
    assert!(Annotation::new("ann-1", AnnotationTarget::Text(String::new()), "pron").is_err());
    assert!(Annotation::new(
        "ann-1",
        AnnotationTarget::Map(serde_json::Map::new()),
        "pron"
    )
    .is_err());
    assert!(Annotation::new("ann-1", target(), "").is_err());
    assert!(AnnotationTarget::from_value(Value::Null).is_err());
    assert!(AnnotationTarget::from_value(json!(42)).is_err());
    assert!(AnnotationTarget::from_value(json!([])).is_err());
    assert!(AnnotationTarget::from_value(json!("")).is_err());
    assert!(AnnotationTarget::from_value(json!({})).is_err());
}

#[test]
fn annotation_is_carried_by_document_and_validated_there() {
    let annotation = annotation();
    let document = Document::default().with_annotations(vec![annotation.clone()]);

    assert_eq!(document.annotations, vec![annotation.clone()]);
    let valid_nodes = DocumentNodes {
        annotations: vec![Node::Annotation(annotation)],
        ..DocumentNodes::default()
    };
    assert_eq!(
        Document::from_nodes(valid_nodes).unwrap().annotations.len(),
        1
    );

    let invalid_nodes = DocumentNodes {
        annotations: vec![Node::Text("not-an-annotation".to_string())],
        ..DocumentNodes::default()
    };
    let error = Document::from_nodes(invalid_nodes).unwrap_err();
    assert!(error
        .to_string()
        .contains("annotations must contain only Content::Annotation instances"));
}

// ---- spec/arrolio/content/document_typing_spec.rb ----

#[test]
fn document_accepts_only_sections_in_sections() {
    let valid_section = Section::new().with_title("A").with_level(1);
    let doc = Document::new(Metadata::new(), vec![valid_section.clone()]);
    assert_eq!(doc.sections, vec![valid_section]);

    let nodes = DocumentNodes {
        sections: vec![Node::Section(Section::new().with_title("A"))],
        ..DocumentNodes::default()
    };
    assert_eq!(Document::from_nodes(nodes).unwrap().sections.len(), 1);
}

#[test]
fn document_rejects_a_paragraph_in_sections() {
    let invalid_item = para("x");
    let nodes = DocumentNodes {
        sections: vec![Node::from(invalid_item)],
        ..DocumentNodes::default()
    };
    let error = Document::from_nodes(nodes).unwrap_err();
    assert!(error
        .to_string()
        .contains("sections must contain only Content::Section"));
    assert!(error.to_string().contains("Paragraph"));
}

#[test]
fn document_rejects_a_paragraph_in_preface() {
    let nodes = DocumentNodes {
        preface: vec![Node::from(para("x"))],
        ..DocumentNodes::default()
    };
    let error = Document::from_nodes(nodes).unwrap_err();
    assert!(error
        .to_string()
        .contains("preface must contain only Content::Section"));
}

#[test]
fn document_rejects_a_paragraph_in_bibliography() {
    let nodes = DocumentNodes {
        bibliography: vec![Node::from(para("x"))],
        ..DocumentNodes::default()
    };
    let error = Document::from_nodes(nodes).unwrap_err();
    assert!(error
        .to_string()
        .contains("bibliography must contain only Content::Section"));
}

// ---- spec/arrolio/content/footnote_spec.rb ----

fn footnote_body() -> Vec<Node> {
    vec![para("A note about load cells.").into()]
}

#[test]
fn footnote_carries_marker_and_body() {
    let body = footnote_body();
    let footnote = Footnote::new("1", body.clone());
    assert_eq!(footnote.marker, "1");
    assert_eq!(footnote.body, body);
}

#[test]
fn footnote_extracts_body_text_from_paragraphs() {
    let footnote = Footnote::new("1", footnote_body());
    assert_eq!(footnote.body_text(), "A note about load cells.");
}

#[test]
fn footnote_defaults_style_id_to_footnote() {
    let footnote = Footnote::new("*", footnote_body());
    assert_eq!(footnote.style_id, "footnote");
}

#[test]
fn footnote_is_empty_when_marker_and_body_are_empty() {
    assert!(Footnote::new("", vec![]).is_empty());
    assert!(!Footnote::new("1", vec![]).is_empty());
    assert!(!Footnote::new("", footnote_body()).is_empty());
}

#[test]
fn footnote_compares_by_value() {
    let a = Footnote::new("1", footnote_body()).with_id("fn1");
    let b = Footnote::new("1", footnote_body()).with_id("fn1");
    assert_eq!(a, b);
    assert_ne!(a, Footnote::new("2", footnote_body()).with_id("fn1"));
}

// ---- spec/arrolio/content/heading_hyperlink_formula_spec.rb ----

#[test]
fn heading_carries_level_number_title_id_and_style_id() {
    let heading = Heading::new(2, "Range and capacity")
        .with_number("3.5")
        .with_id("sec-3-5")
        .with_style_id("heading_2");
    assert_eq!(heading.level, 2);
    assert_eq!(heading.number.as_deref(), Some("3.5"));
    assert_eq!(heading.title, "Range and capacity");
    assert_eq!(heading.id.as_deref(), Some("sec-3-5"));
    assert_eq!(heading.style_id, "heading_2");
}

#[test]
fn heading_defaults_style_id_to_heading_1() {
    let heading = Heading::new(1, "Intro");
    assert_eq!(heading.style_id, "heading_1");
}

#[test]
fn heading_is_inline_header_when_number_present_but_title_empty() {
    let heading = Heading::new(2, "").with_number("2.1");
    assert!(heading.inline_header());
}

#[test]
fn heading_is_not_inline_header_when_both_number_and_title_are_present() {
    let full = Heading::new(1, "Introduction").with_number("1");
    assert!(!full.inline_header());
}

#[test]
fn heading_is_not_inline_header_when_number_is_missing() {
    let heading = Heading::new(1, "Standalone Title");
    assert!(!heading.inline_header());
}

#[test]
fn heading_compares_by_value() {
    let a = Heading::new(1, "A").with_number("1");
    let b = Heading::new(1, "A").with_number("1");
    assert_eq!(a, b);
}

#[test]
fn hyperlink_carries_runs_and_target_uri() {
    let runs = vec![InlineRun::new("click here")];
    let link = Hyperlink::new(runs.clone(), "https://example.com");
    assert_eq!(link.runs, runs);
    assert_eq!(link.target, "https://example.com");
    assert!(link.external());
    assert!(!link.internal());
}

#[test]
fn hyperlink_marks_internal_links() {
    let runs = vec![InlineRun::new("click here")];
    let link = Hyperlink::new(runs, "sec-3-5").with_internal(true);
    assert!(link.internal());
    assert!(!link.external());
}

#[test]
fn hyperlink_compares_by_value() {
    let runs = vec![InlineRun::new("click here")];
    let a = Hyperlink::new(runs.clone(), "https://x.com");
    let b = Hyperlink::new(runs, "https://x.com");
    assert_eq!(a, b);
}

#[test]
fn formula_carries_mathml_and_text_fallback() {
    let formula = Formula::new("<msub><mi>D</mi></msub>", "D_sub");
    assert_eq!(formula.mathml, "<msub><mi>D</mi></msub>");
    assert_eq!(formula.text_fallback, "D_sub");
    assert_eq!(formula.style_id, "body");
}

#[test]
fn formula_compares_by_value() {
    let a = Formula::new("x", "x");
    let b = Formula::new("x", "x");
    assert_eq!(a, b);
    assert_ne!(a, Formula::new("x", "y"));
}

// ---- spec/arrolio/content/page_break_spec.rb ----

#[test]
fn page_break_creates_with_no_arguments() {
    let page_break = PageBreak::new();
    assert_eq!(page_break.id, None);
}

#[test]
fn page_break_accepts_an_optional_id() {
    let page_break = PageBreak::new().with_id("break-1");
    assert_eq!(page_break.id.as_deref(), Some("break-1"));
}

#[test]
fn page_break_compares_by_value() {
    let a = PageBreak::new().with_id("x");
    let b = PageBreak::new().with_id("x");
    assert_eq!(a, b);
    assert_ne!(a, PageBreak::new());
}

// ---- spec/arrolio/content/preformatted_spec.rb ----

#[test]
fn preformatted_stores_lines_as_an_array_of_strings() {
    let pref = Preformatted::new(["line 1", "line 2"]);
    assert_eq!(pref.lines, vec!["line 1", "line 2"]);
}

#[test]
fn preformatted_joins_lines_with_newlines_for_text() {
    let pref = Preformatted::new(["a", "b", "c"]);
    assert_eq!(pref.text(), "a\nb\nc");
}

#[test]
fn preformatted_defaults_style_id_to_preformatted() {
    let pref = Preformatted::new(["x"]);
    assert_eq!(pref.style_id, "preformatted");
}

#[test]
fn preformatted_accepts_a_language_hint() {
    let pref = Preformatted::new(["x = 1"]).with_language("ruby");
    assert_eq!(pref.language.as_deref(), Some("ruby"));
}

#[test]
fn preformatted_is_empty_when_all_lines_are_empty() {
    assert!(Preformatted::new(["", ""]).is_empty());
}

#[test]
fn preformatted_is_not_empty_when_any_line_has_content() {
    assert!(!Preformatted::new(["", "x"]).is_empty());
}

#[test]
fn preformatted_compares_by_value() {
    let a = Preformatted::new(["x"]).with_language("rb");
    let b = Preformatted::new(["x"]).with_language("rb");
    assert_eq!(a, b);
}

// ---- spec/arrolio/content/semantic_types_spec.rb ----

#[test]
fn note_carries_label_body_and_style_id() {
    let body = vec![Node::from(para("text"))];
    let note = Note::new(body.clone()).with_label("NOTE 1");
    assert_eq!(note.label, "NOTE 1");
    assert_eq!(note.body, body);
    assert_eq!(note.style_id, "note");
}

#[test]
fn note_joins_body_paragraph_text_via_body_text() {
    let note = Note::new(vec![para("text").into()]);
    assert_eq!(note.body_text(), "text");
}

#[test]
fn note_defaults_label_to_empty_string() {
    let note = Note::new(vec![para("text").into()]);
    assert_eq!(note.label, "");
}

#[test]
fn note_compares_by_value() {
    let body = vec![Node::from(para("text"))];
    let a = Note::new(body.clone()).with_label("X");
    let b = Note::new(body).with_label("X");
    assert_eq!(a, b);
}

#[test]
fn note_is_empty_when_all_body_paragraphs_are_empty() {
    let empty_body = vec![Node::from(Paragraph::new(vec![]))];
    assert!(Note::new(empty_body).is_empty());
    assert!(!Note::new(vec![Node::from(para("text"))]).is_empty());
}

#[test]
fn example_defaults_style_id_to_example() {
    let body = vec![Node::from(para("ex"))];
    assert_eq!(Example::new(body).style_id, "example");
}

#[test]
fn example_compares_by_value() {
    let body = vec![Node::from(para("ex"))];
    let a = Example::new(body.clone()).with_label("EX 1");
    let b = Example::new(body).with_label("EX 1");
    assert_eq!(a, b);
}

#[test]
fn term_entry_carries_number_preferred_definition_and_source() {
    let entry = TermEntry::new()
        .with_number("3.1.1")
        .with_preferred("calibration")
        .with_source("[ISO 9000]");
    assert_eq!(entry.number.as_deref(), Some("3.1.1"));
    assert_eq!(
        entry.preferred.as_deref().map(Node::text),
        Some("calibration".to_string())
    );
    assert_eq!(
        entry.source.as_deref().map(Node::text),
        Some("[ISO 9000]".to_string())
    );
    assert_eq!(entry.style_id, "term");
}

#[test]
fn term_entry_is_empty_when_all_fields_are_nil() {
    assert!(TermEntry::new().is_empty());
    assert!(!TermEntry::new().with_number("1").is_empty());
    assert!(!TermEntry::new().with_preferred("x").is_empty());
}

#[test]
fn term_entry_compares_by_value() {
    let a = TermEntry::new().with_number("1").with_preferred("x");
    let b = TermEntry::new().with_number("1").with_preferred("x");
    assert_eq!(a, b);
}

#[test]
fn figure_group_carries_image_and_caption() {
    let image = Image::new("img.png");
    let caption = para("Fig. 1");
    let group = FigureGroup::new()
        .with_image(image.clone())
        .with_caption(caption.clone());
    assert_eq!(group.image, Some(image));
    assert_eq!(group.caption, Some(caption));
    assert_eq!(group.style_id, "figure");
    assert!(!group.is_empty());
    assert!(FigureGroup::new().is_empty());
}

#[test]
fn figure_group_compares_by_value() {
    let image = Image::new("img.png");
    let caption = para("Fig. 1");
    let a = FigureGroup::new()
        .with_image(image.clone())
        .with_caption(caption.clone());
    let b = FigureGroup::new().with_image(image).with_caption(caption);
    assert_eq!(a, b);
}

#[test]
fn bibliography_item_carries_tag_and_formattedref() {
    let reference = para("Smith 2020");
    let item = BibliographyItem::new(reference.clone()).with_tag("[Smith2020]");
    assert_eq!(item.tag.as_deref(), Some("[Smith2020]"));
    assert_eq!(item.formattedref, Some(reference));
    assert_eq!(item.text(), "Smith 2020");
    assert_eq!(item.style_id, "bibitem");
}

#[test]
fn bibliography_item_compares_by_value() {
    let reference = para("Smith 2020");
    let a = BibliographyItem::new(reference.clone()).with_tag("[X]");
    let b = BibliographyItem::new(reference).with_tag("[X]");
    assert_eq!(a, b);
}

// ---- spec/arrolio/models_spec.rb (content model cases) ----

#[test]
fn index_entry_stores_term_and_page_numbers() {
    let entry = IndexEntry::new("load cell", [3, 7, 12]);
    assert_eq!(entry.term, "load cell");
    assert_eq!(entry.page_numbers, vec![3, 7, 12]);
}

#[test]
fn index_entry_deduplicates_and_sorts_page_numbers() {
    let entry = IndexEntry::new("x", [5, 3, 3, 1]);
    assert_eq!(entry.page_numbers, vec![1, 3, 5]);
}

#[test]
fn index_entry_returns_first_letter_for_alphabetical_grouping() {
    let entry = IndexEntry::new("Metrology", [1]);
    assert_eq!(entry.first_letter(), "M");
    assert_eq!(IndexEntry::new("", []).first_letter(), "");
}

#[test]
fn index_entry_formats_page_numbers_as_comma_separated_string() {
    let entry = IndexEntry::new("x", [1, 3, 5]);
    assert_eq!(entry.page_numbers_str(), "1, 3, 5");
}

#[test]
fn index_entry_add_page_is_immutable_and_appends_new_pages() {
    let entry = IndexEntry::new("x", [1, 3, 5]);
    assert_eq!(entry.add_page(3), entry);
    assert_eq!(entry.page_numbers, vec![1, 3, 5]);
    let updated = entry.add_page(7);
    assert_eq!(updated.page_numbers, vec![1, 3, 5, 7]);
    // Ruby `add_page` appends without re-sorting a new page.
    assert_eq!(entry.add_page(0).page_numbers, vec![1, 3, 5, 0]);
}

#[test]
fn form_field_stores_type_name_value_and_geometry() {
    let field = FormField::new("text", "username", 1, 100.0, 200.0, 200.0, 20.0)
        .with_value(json!("default"));
    assert_eq!(field.field_type, "text");
    assert_eq!(field.name, "username");
    assert_eq!(field.value, Some(json!("default")));
    assert_eq!(field.page_number, 1);
    assert_eq!(field.x, 100.0);
    assert_eq!(field.y, 200.0);
    assert_eq!(field.width, 200.0);
    assert_eq!(field.height, 20.0);
    assert_eq!(field.style_id, "form_field");
    assert!(field.is_text());
    assert!(!field.is_checkbox());
    assert!(!field.is_radio());
}

#[test]
fn form_field_detects_checkbox_type() {
    let field = FormField::new("checkbox", "agree", 1, 0.0, 0.0, 15.0, 15.0);
    assert!(field.is_checkbox());
    assert!(!field.is_text());
}

#[test]
fn form_field_declares_supported_types() {
    assert_eq!(FormField::TYPES, ["text", "checkbox", "radio", "signature"]);
    let radio = FormField::new("radio", "choice", 1, 0.0, 0.0, 15.0, 15.0);
    assert!(radio.is_radio());
}

// ---- Additional parity coverage ----

#[test]
fn document_exposes_metadata_lookups_and_defaults() {
    let doc = Document::default();
    assert_eq!(doc.style_id, "document");
    assert_eq!(doc.title(), None);

    let doc = Document::new(
        metadata(&[
            ("title", json!("Title")),
            ("docidentifier", json!("ARO-1")),
            ("edition", json!("2")),
        ]),
        vec![],
    );
    assert_eq!(doc.title(), Some(&json!("Title")));
    assert_eq!(doc.docidentifier(), Some(&json!("ARO-1")));
    assert_eq!(doc.edition(), Some(&json!("2")));
}

#[test]
fn section_defaults_level_style_and_heading_predicate() {
    let section = Section::new();
    assert_eq!(section.level, 1);
    assert_eq!(section.style_id, "section_body");
    assert_eq!(section.title_style_id, "heading_1");
    assert!(!section.heading());

    assert!(Section::new().with_title("A").heading());
    // An empty title is still a present title in Ruby.
    assert!(Section::new().with_title("").heading());
}

#[test]
fn section_level_updates_auto_title_style_but_preserves_explicit_override() {
    let section = Section::new().with_level(3);
    assert_eq!(section.title_style_id, "heading_3");
    let section = Section::new().with_title_style_id("custom").with_level(2);
    assert_eq!(section.title_style_id, "custom");
}

#[test]
fn paragraph_text_joins_runs_and_emptiness_ignores_whitespace() {
    let paragraph = Paragraph::new(vec![
        InlineRun::new("Hello, "),
        InlineRun::styled("world", "strong"),
    ]);
    assert_eq!(paragraph.text(), "Hello, world");
    assert!(!paragraph.is_empty());
    assert!(Paragraph::new(vec![]).is_empty());
    assert!(Paragraph::new(vec![InlineRun::new("   ")]).is_empty());
    assert_eq!(paragraph.style_id, "body");
}

#[test]
fn node_text_and_emptiness_delegate_to_child_nodes() {
    assert_eq!(Node::from(para("hello")).text(), "hello");
    assert_eq!(Node::Text("bare".to_string()).text(), "bare");
    assert!(Node::from(para("")).is_empty());
    assert!(!Node::from(para("hello")).is_empty());

    let note = Note::new(vec![
        Node::from(para("first")),
        Node::Text("second".to_string()),
    ]);
    assert_eq!(note.body_text(), "first second");
}

#[test]
fn list_ordered_and_bullet_predicates_and_item_text() {
    let list = List::new(vec![ListItem::new(vec![
        Node::from(para("one")),
        Node::Text("two".to_string()),
    ])
    .with_marker("1.")]);
    assert!(list.bullet());
    assert!(!list.ordered());
    assert_eq!(list.style_id, "list");
    assert_eq!(list.items[0].text(), "one two");
    assert_eq!(list.items[0].marker.as_deref(), Some("1."));

    let ordered = list.with_kind("ordered");
    assert!(ordered.ordered());
    assert!(!ordered.bullet());
}

#[test]
fn table_rows_and_column_count_account_for_colspan() {
    let table = Table::new(
        vec![TableRow::new(vec![
            TableCell::from_text("h1").with_colspan(2),
            TableCell::from_text("h2"),
        ])],
        vec![TableRow::from_texts(["a", "b", "c"])],
    );
    assert_eq!(table.rows().len(), 2);
    assert_eq!(table.column_count(), 3);
    assert_eq!(table.header[0].len(), 2);
    assert_eq!(table.body[0].len(), 3);
    assert_eq!(table.style_id, "table");
    let cell_count: usize = (&table).into_iter().map(|row| row.len()).sum();
    assert_eq!(cell_count, 5);
}

#[test]
fn table_cell_carries_spans_alignment_and_style() {
    let cell = TableCell::from_text("x")
        .with_colspan(2)
        .with_rowspan(3)
        .with_style_id("table_header_cell")
        .with_align("center")
        .with_valign("middle");
    assert_eq!(cell.colspan, 2);
    assert_eq!(cell.rowspan, 3);
    assert_eq!(cell.style_id, "table_header_cell");
    assert_eq!(cell.align.as_deref(), Some("center"));
    assert_eq!(cell.valign.as_deref(), Some("middle"));
    assert_eq!(cell.text(), "x");
}

#[test]
fn table_row_tracks_min_height_and_iterates_cells() {
    let row = TableRow::new(vec![TableCell::from_text("a"), TableCell::from_text("b")])
        .with_min_height(12.5);
    assert_eq!(row.min_height, 12.5);
    let texts: Vec<String> = (&row).into_iter().map(TableCell::text).collect();
    assert_eq!(texts, vec!["a", "b"]);
}

#[test]
fn image_carries_source_dimensions_alt_and_style() {
    let image = Image::new("img.png")
        .with_width(100.0)
        .with_height(50.0)
        .with_alt("alt")
        .with_id("img-1");
    assert_eq!(image.src, "img.png");
    assert_eq!(image.width, Some(100.0));
    assert_eq!(image.height, Some(50.0));
    assert_eq!(image.alt.as_deref(), Some("alt"));
    assert_eq!(image.style_id, "figure_image");
    assert_eq!(image.id.as_deref(), Some("img-1"));
}

#[test]
fn paragraph_builder_builds_strong_em_and_link_runs() {
    let doc = Document::build(Metadata::new(), |b| {
        b.section(SectionOptions::new().with_title("S"), |s| {
            s.paragraph_with(ParagraphOptions::new().with_id("p1"), |p| {
                p.text("plain ");
                p.strong("bold ");
                p.em("italic ");
                p.link("link", "https://example.com");
            });
        });
    });
    let paragraph = match &doc.sections[0].children[0] {
        Node::Paragraph(paragraph) => paragraph,
        other => panic!("expected Paragraph, got {}", other.kind_name()),
    };
    assert_eq!(paragraph.id.as_deref(), Some("p1"));
    assert_eq!(paragraph.style_id, "body");
    assert_eq!(paragraph.text(), "plain bold italic link");
    assert_eq!(paragraph.inline_runs.len(), 4);
    assert_eq!(paragraph.inline_runs[0].style_id, "inline");
    assert_eq!(paragraph.inline_runs[1].style_id, "strong");
    assert_eq!(paragraph.inline_runs[2].style_id, "em");
    assert_eq!(paragraph.inline_runs[3].style_id, "link");
    assert_eq!(
        paragraph.inline_runs[3].href.as_deref(),
        Some("https://example.com")
    );
}

#[test]
fn nested_section_builder_inherits_level_and_style() {
    let doc = Document::build(Metadata::new(), |b| {
        b.section(
            SectionOptions::new()
                .with_title("Top")
                .with_style_id("section_body_1"),
            |s| {
                s.section(SectionOptions::new().with_title("Nested"), |s2| {
                    s2.paragraph("x");
                });
            },
        );
    });
    let top = &doc.sections[0];
    assert_eq!(top.level, 1);
    assert_eq!(top.style_id, "section_body_1");
    assert_eq!(top.title_style_id, "heading_1");
    let nested = match &top.children[0] {
        Node::Section(section) => section,
        other => panic!("expected Section, got {}", other.kind_name()),
    };
    assert_eq!(nested.level, 2);
    assert_eq!(nested.style_id, "section_body_1");
    assert_eq!(nested.title_style_id, "heading_2");
}

#[test]
fn section_builder_list_and_table_children_keep_produced_tree() {
    let doc = Document::build(Metadata::new(), |b| {
        b.section(SectionOptions::new().with_title("S"), |s| {
            s.list_with(
                vec![ListItem::new(vec![Node::from(para("item"))])],
                ListOptions::new().with_kind("ordered").with_id("list-1"),
            );
            s.table_with(
                vec![TableRow::from_texts(["h1", "h2"])],
                vec![TableRow::from_texts(["a", "b"])],
                TableOptions::new()
                    .with_column_widths(vec![50.0, 50.0])
                    .with_id("table-1"),
            );
        });
    });
    let section = &doc.sections[0];
    assert_eq!(section.children.len(), 2);
    match &section.children[0] {
        Node::List(list) => {
            assert!(list.ordered());
            assert_eq!(list.id.as_deref(), Some("list-1"));
        }
        other => panic!("expected List, got {}", other.kind_name()),
    }
    match &section.children[1] {
        Node::Table(table) => {
            assert_eq!(table.id.as_deref(), Some("table-1"));
            assert_eq!(table.column_widths, Some(vec![50.0, 50.0]));
            assert_eq!(table.rows().len(), 2);
        }
        other => panic!("expected Table, got {}", other.kind_name()),
    }
}

#[test]
fn builder_usable_directly_and_returns_self_for_chaining() {
    let mut builder = Builder::new(metadata(&[("title", json!("T"))]));
    builder
        .section(SectionOptions::new().with_title("One"), |s| {
            s.paragraph("a");
        })
        .section(SectionOptions::new().with_title("Two"), |s| {
            s.paragraph("b");
        });
    let doc = builder.to_document();
    assert_eq!(doc.sections.len(), 2);
    assert_eq!(doc.title(), Some(&json!("T")));
}

#[test]
fn document_preface_bibliography_cover_and_footnotes_are_carried() {
    let cover = metadata(&[("title_part", json!("Part 1"))]);
    let doc = Document::new(Metadata::new(), vec![Section::new().with_title("Body")])
        .with_preface(vec![Section::new().with_title("Foreword")])
        .with_bibliography(vec![Section::new().with_title("Bibliography")])
        .with_cover(cover.clone())
        .with_footnotes(vec![Footnote::new("1", footnote_body())])
        .with_title_block(para("Title block"));
    assert_eq!(doc.preface.len(), 1);
    assert_eq!(doc.bibliography.len(), 1);
    assert_eq!(doc.cover, Some(cover));
    assert_eq!(doc.footnotes.len(), 1);
    assert!(doc.title_block.is_some());
}

#[test]
fn document_from_nodes_accepts_valid_parts_and_style_override() {
    let parts = DocumentNodes {
        metadata: metadata(&[("title", json!("T"))]),
        sections: vec![Node::Section(Section::new().with_title("Body"))],
        preface: vec![Node::Section(Section::new().with_title("Foreword"))],
        bibliography: vec![Node::Section(Section::new().with_title("Bib"))],
        style_id: Some("custom_document".to_string()),
        ..DocumentNodes::default()
    };
    let doc = Document::from_nodes(parts).unwrap();
    assert_eq!(doc.sections.len(), 1);
    assert_eq!(doc.preface.len(), 1);
    assert_eq!(doc.bibliography.len(), 1);
    assert_eq!(doc.style_id, "custom_document");
}

#[test]
fn formula_and_inline_run_node_conversions_preserve_kind() {
    let node = Node::from(Formula::new("m", "t"));
    assert_eq!(node.kind_name(), "Formula");
    assert_eq!(node.text(), "t");
    let node = Node::from(Preformatted::new(["a", "b"]));
    assert_eq!(node.text(), "a\nb");
    let node = Node::from(PageBreak::new().with_id("pb"));
    assert_eq!(node.kind_name(), "PageBreak");
}
