use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{json, Value};

use arrolio::content_model::{
    BaselineShift, BibliographyItem, Document, Example, FigureGroup, Image, InlineRun, List,
    ListItem, Node, Note, Paragraph, Preformatted, Section, Table, TableCell, TableRow, TermEntry,
};
use arrolio::flowables::{
    Flowable, ListFlowable, ListMarker, NoteFlowable, NoteLabelMode, PlacedBox, TextFlowable,
};
use arrolio::generic_flow_builder::GenericFlowBuilder;
use arrolio::layout_spec::LayoutSpec;
use arrolio::layout_spec::Loader;
use arrolio::textlayout::ParagraphRun;

fn fixture_path(flavor: &str, file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors")
        .join(flavor)
        .join(file)
}

fn layout_spec() -> LayoutSpec {
    let path = fixture_path("sample", "layout_spec.yml");
    Loader::load(path.to_str().expect("utf-8 path")).expect("layout spec loads")
}

fn flow_rules_value() -> Value {
    let text = std::fs::read_to_string(fixture_path("sample", "flow_rules.yml"))
        .expect("flow rules readable");
    yeptris::from_str::<Value>(&text).expect("flow rules parse")
}

fn builder_with(rules: Value) -> GenericFlowBuilder {
    GenericFlowBuilder::new(layout_spec(), rules, None).expect("builder")
}

fn builder() -> GenericFlowBuilder {
    builder_with(flow_rules_value())
}

fn metadata(pairs: &[(&str, &str)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), json!(value)))
        .collect()
}

fn paragraph(text: &str) -> Paragraph {
    Paragraph::new(vec![InlineRun::new(text)]).with_style_id("body")
}

fn section(title: Option<&str>, number: Option<&str>, level: u32, children: Vec<Node>) -> Section {
    let mut result = Section::new()
        .with_level(level)
        .with_children(children)
        .with_style_id(format!("section_body_{level}"))
        .with_title_style_id("heading_1");
    if let Some(title) = title {
        result = result.with_title(title);
    }
    if let Some(number) = number {
        result = result.with_number(number);
    }
    result
}

fn make_document(metadata: BTreeMap<String, Value>, sections: Vec<Section>) -> Document {
    Document::new(metadata, sections)
}

fn collect_text_flowables<'a>(flowable: &'a Flowable, out: &mut Vec<&'a TextFlowable>) {
    match flowable {
        Flowable::Text(text) => out.push(text),
        Flowable::Group(group) => {
            for part in &group.parts {
                collect_text_flowables(part, out);
            }
        }
        _ => {}
    }
}

fn text_flowables(flowables: &[Flowable]) -> Vec<&TextFlowable> {
    let mut texts = Vec::new();
    for flowable in flowables {
        collect_text_flowables(flowable, &mut texts);
    }
    texts
}

fn heading_flowables(flowables: &[Flowable]) -> Vec<&arrolio::flowables::HeadingFlowable> {
    flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::Heading(heading) => Some(heading),
            _ => None,
        })
        .collect()
}

fn note_flowables(flowables: &[Flowable]) -> Vec<&NoteFlowable> {
    flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::Note(note) => Some(note),
            _ => None,
        })
        .collect()
}

fn list_flowables(flowables: &[Flowable]) -> Vec<&ListFlowable> {
    flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::List(list) => Some(list),
            _ => None,
        })
        .collect()
}

fn run_text(runs: &[ParagraphRun]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

fn text_flowable_string(flowable: &TextFlowable) -> String {
    run_text(&flowable.runs)
}

fn joined_text(flowables: &[Flowable]) -> Vec<String> {
    text_flowables(flowables)
        .iter()
        .map(|flowable| text_flowable_string(flowable))
        .collect()
}

#[test]
fn reads_flow_rules_from_a_path_yaml_text_or_hash() {
    let path = fixture_path("sample", "flow_rules.yml");
    let from_path = GenericFlowBuilder::from_path(layout_spec(), &path, None).expect("path rules");
    let from_value = GenericFlowBuilder::from_value(layout_spec(), flow_rules_value(), None)
        .expect("value rules");
    assert_eq!(from_path.rules(), from_value.rules());
    assert_eq!(from_path.layout_spec(), &layout_spec());

    let from_yaml =
        GenericFlowBuilder::from_yaml(layout_spec(), "page_sequences:\n  - role: body\n", None)
            .expect("yaml rules");
    assert_eq!(
        from_yaml.rules()["page_sequences"][0]["role"],
        json!("body")
    );
}

#[test]
fn builds_a_cover_sequence_with_text_and_spacers() {
    let document = make_document(metadata(&[("docidentifier", "OIML R 60-1")]), Vec::new())
        .with_cover(metadata(&[("docidentifier", "OIML R 60-1")]));
    let flowables = builder().build(&document);
    let roles: Vec<String> = flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::PageSequence(sequence) => Some(sequence.role.clone()),
            _ => None,
        })
        .collect();
    assert!(roles.contains(&"cover".to_string()));
    assert!(flowables
        .iter()
        .any(|flowable| matches!(flowable, Flowable::Spacer(_))));
    let texts = joined_text(&flowables);
    assert!(texts.iter().any(|text| text.contains("OIML R 60-1")));
    assert!(texts.iter().any(|text| text.contains("Sample document")));
}

#[test]
fn renders_a_body_section_with_heading_and_paragraphs() {
    let document = make_document(
        metadata(&[("docidentifier", "OIML R 60-1")]),
        vec![section(
            Some("Scope"),
            Some("1"),
            1,
            vec![Node::Paragraph(paragraph("Hello world"))],
        )],
    )
    .with_cover(metadata(&[("docidentifier", "OIML R 60-1")]));
    let flowables = builder().build(&document);
    let headings = heading_flowables(&flowables);
    assert_eq!(headings.len(), 1);
    assert_eq!(headings[0].title, "Scope");
    assert!(text_flowables(&flowables).len() >= 2);
}

#[test]
fn inlines_the_section_number_when_the_section_has_no_title() {
    let inline_section = section(
        None,
        Some("1.1"),
        2,
        vec![Node::Paragraph(paragraph("continued"))],
    );
    let document = Document::new(metadata(&[("docidentifier", "X")]), vec![inline_section]);
    let flowables = builder().build(&document);
    let texts = joined_text(&flowables);
    assert!(texts.iter().any(|text| text.contains("1.1")));
    let body = text_flowables(&flowables)
        .into_iter()
        .find(|flowable| text_flowable_string(flowable).contains("continued"))
        .expect("inline-numbered paragraph");
    assert_eq!(body.runs[0].text, "1.1 ");
}

#[test]
fn term_entry_emits_number_preferred_definition_and_source_separately() {
    let entry = TermEntry::new()
        .with_number("3.1.9")
        .with_preferred(paragraph("sealing"))
        .with_definition(vec![Node::Paragraph(paragraph(
            "means intended to protect",
        ))])
        .with_source(paragraph("[SOURCE: OIML V 1:2013, 2.20[1]]"));
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("Scope"),
            Some("1"),
            1,
            vec![Node::TermEntry(entry)],
        )],
    );
    let flowables = builder().build(&document);
    let texts = joined_text(&flowables);
    assert!(texts.iter().any(|text| text == "3.1.9"));
    assert!(texts.iter().any(|text| text == "sealing"));
    assert!(texts.iter().any(|text| text.contains("means intended")));
    assert!(texts.iter().any(|text| text.contains("[SOURCE:")));
}

#[test]
fn term_definition_spacing_widows_and_note_spacing_follow_rules() {
    let mut rules = flow_rules_value();
    rules["term"] = json!({
        "definition_widows": 2,
        "definition_paragraph_space_before": 5,
        "source_space_before": 4,
        "note_spacing": 3
    });
    let note = Note::new(vec![Node::Paragraph(paragraph("note body"))]).with_label("NOTE");
    let entry = TermEntry::new()
        .with_number("1.1")
        .with_preferred(paragraph("term"))
        .with_definition(vec![
            Node::Paragraph(paragraph("first definition")),
            Node::Paragraph(paragraph("second definition")),
            Node::Note(note),
        ]);
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("Scope"),
            Some("1"),
            1,
            vec![Node::TermEntry(entry)],
        )],
    );
    let flowables = builder_with(rules).build(&document);

    let first = text_flowables(&flowables)
        .into_iter()
        .find(|flowable| text_flowable_string(flowable).contains("first definition"))
        .expect("first definition");
    assert_eq!(first.style.widows, 2);

    let second = text_flowables(&flowables)
        .into_iter()
        .find(|flowable| text_flowable_string(flowable).contains("second definition"))
        .expect("second definition");
    assert_eq!(second.style.margin_top, 5.0);

    let grouped = flowables
        .iter()
        .find_map(|flowable| match flowable {
            Flowable::Group(group) if matches!(group.parts.first(), Some(Flowable::Spacer(_))) => {
                Some(group)
            }
            _ => None,
        })
        .expect("term note wrapped in a group with spacers");
    assert_eq!(grouped.parts.len(), 3);
    assert!(matches!(grouped.parts[0], Flowable::Spacer(_)));
    assert!(matches!(grouped.parts[2], Flowable::Spacer(_)));
    assert!(!grouped.style.keep_together);
    assert!(!grouped.keep_together);
}

#[test]
fn term_without_number_omits_the_number_flowable() {
    let entry = TermEntry::new().with_preferred(paragraph("x"));
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("Scope"),
            Some("1"),
            1,
            vec![Node::TermEntry(entry)],
        )],
    );
    let flowables = builder().build(&document);
    assert!(joined_text(&flowables)
        .iter()
        .any(|text| text.contains('x')));
}

#[test]
fn bibliography_item_emits_note_flowable_with_tag_marker() {
    let reference =
        Paragraph::new(vec![InlineRun::new("Some Reference Text")]).with_style_id("bibitem");
    let item = BibliographyItem::new(reference).with_tag("[1]");
    let section = section(
        Some("Bibliography"),
        None,
        1,
        vec![Node::BibliographyItem(item)],
    );
    let document = Document::new(metadata(&[("docidentifier", "X")]), vec![section]);
    let flowables = builder().build(&document);
    let notes = note_flowables(&flowables);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].label_text, "[1]");
    assert_eq!(notes[0].marker_width, 24.0);
    let body = notes[0].body();
    assert_eq!(body.len(), 1);
    match &body[0] {
        Flowable::Text(text) => assert_eq!(text_flowable_string(text), "Some Reference Text"),
        other => panic!("expected text body, got {other:?}"),
    }
}

#[test]
fn bibliography_item_falls_back_to_paragraph_when_tag_is_empty() {
    let reference =
        Paragraph::new(vec![InlineRun::new("No Tag Reference")]).with_style_id("bibitem");
    let item = BibliographyItem::new(reference).with_tag("");
    let section = section(
        Some("Bibliography"),
        None,
        1,
        vec![Node::BibliographyItem(item)],
    );
    let document = Document::new(metadata(&[("docidentifier", "X")]), vec![section]);
    let flowables = builder().build(&document);
    assert!(note_flowables(&flowables).is_empty());
    assert!(joined_text(&flowables)
        .iter()
        .any(|text| text.contains("No Tag Reference")));
}

#[test]
fn bibliography_item_without_formattedref_still_emits_note() {
    let item = BibliographyItem {
        tag: Some("[X]".to_string()),
        ..BibliographyItem::default()
    };
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::BibliographyItem(item)],
        )],
    );
    let flowables = builder().build(&document);
    assert_eq!(note_flowables(&flowables).len(), 1);
}

#[test]
fn note_emits_a_single_note_flowable_with_grouped_body() {
    let note = Note::new(vec![Node::Paragraph(paragraph("Body of the note."))]).with_label("NOTE");
    let section = section(Some("Section"), Some("1"), 1, vec![Node::Note(note)]);
    let document = Document::new(metadata(&[("docidentifier", "X")]), vec![section]);
    let flowables = builder().build(&document);
    let notes = note_flowables(&flowables);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].label_text, "NOTE: ");
    assert_eq!(notes[0].body().len(), 1);
    assert!(notes[0].hanging_list().is_some());
}

#[test]
fn note_preserves_multi_paragraph_body_and_applies_body_spacing() {
    let mut rules = flow_rules_value();
    rules["note"] = json!({ "body_spacing": 7 });
    let note = Note::new(vec![
        Node::Paragraph(paragraph("first")),
        Node::Paragraph(paragraph("second")),
    ])
    .with_label("WARNING");
    let section = section(Some("S"), Some("1"), 1, vec![Node::Note(note)]);
    let document = Document::new(metadata(&[("docidentifier", "X")]), vec![section]);
    let flowables = builder_with(rules).build(&document);
    let notes = note_flowables(&flowables);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].body().len(), 3);
    assert!(matches!(notes[0].body()[1], Flowable::Spacer(_)));
    assert_eq!(notes[0].label_text, "WARNING: ");
}

#[test]
fn note_label_suffix_and_stripping_follow_rules() {
    let mut rules = flow_rules_value();
    rules["note"] = json!({ "label_suffix": "。" });
    let note = Note::new(vec![Node::Paragraph(paragraph("body"))]).with_label("NOTE: ");
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(Some("S"), Some("1"), 1, vec![Node::Note(note)])],
    );
    let flowables = builder_with(rules).build(&document);
    let notes = note_flowables(&flowables);
    assert_eq!(notes[0].label_text, "NOTE 。 ");
}

#[test]
fn example_emits_a_block_labeled_note_flowable() {
    let example = Example::new(vec![Node::Paragraph(paragraph("Example body text."))])
        .with_label("EXAMPLE 1");
    let section = section(Some("S"), Some("1"), 1, vec![Node::Example(example)]);
    let document = Document::new(metadata(&[("docidentifier", "X")]), vec![section]);
    let flowables = builder().build(&document);
    let notes = note_flowables(&flowables);
    assert_eq!(notes.len(), 1);
    let note = notes[0];
    assert_eq!(note.label_mode, NoteLabelMode::Block);
    assert_eq!(note.body_indent, 35.4);
    let label = note.block_label().expect("block label");
    assert_eq!(text_flowable_string(label), "EXAMPLE 1:");

    let (boxes, _) = note.emit(100.0, 500.0, 400.0);
    let mut text_boxes: Vec<&arrolio::flowables::PlacedTextBlock> = boxes
        .iter()
        .filter_map(|box_| match box_ {
            PlacedBox::Text(block) => Some(block),
            _ => None,
        })
        .collect();
    text_boxes.sort_by(|left, right| right.y.partial_cmp(&left.y).unwrap());
    let line_text = |block: &arrolio::flowables::PlacedTextBlock| -> String {
        block
            .lines
            .iter()
            .flat_map(|line| line.placed_runs.iter())
            .map(|placed| placed.run.text.as_str())
            .collect()
    };
    assert_eq!(line_text(text_boxes[0]), "EXAMPLE 1:");
    let body_box = text_boxes.last().expect("body box");
    assert!(body_box.x > 100.0);
    assert!(line_text(body_box).contains("Example body text."));
}

#[test]
fn figure_group_emits_figure_flowable_with_image_and_caption() {
    let image = Image::new("img.png");
    let caption = Paragraph::new(vec![InlineRun::new("Fig. 1")]).with_style_id("figure_caption");
    let group = FigureGroup::new().with_image(image).with_caption(caption);
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::FigureGroup(group)],
        )],
    );
    let flowables = builder().build(&document);
    let figure = flowables
        .iter()
        .find_map(|flowable| match flowable {
            Flowable::Figure(figure) => Some(figure),
            _ => None,
        })
        .expect("figure flowable");
    match figure.image() {
        Flowable::Image(image) => {
            assert_eq!(image.src, "img.png");
            assert_eq!(image.natural_width, 400.0);
            assert_eq!(image.natural_height, 300.0);
            assert_eq!(image.display_width, Some(106.0));
        }
        other => panic!("expected image part, got {other:?}"),
    }
    match figure.caption() {
        Flowable::Text(caption) => {
            assert!(text_flowable_string(caption).contains("Fig. 1"));
            assert_eq!(caption.style.margin_top, 0.0);
        }
        other => panic!("expected caption part, got {other:?}"),
    }
}

#[test]
fn figure_group_without_image_emits_only_the_caption() {
    let caption =
        Paragraph::new(vec![InlineRun::new("Caption only")]).with_style_id("figure_caption");
    let group = FigureGroup::new().with_caption(caption);
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::FigureGroup(group)],
        )],
    );
    let flowables = builder().build(&document);
    assert!(joined_text(&flowables)
        .iter()
        .any(|text| text.contains("Caption only")));
    assert!(!flowables
        .iter()
        .any(|flowable| matches!(flowable, Flowable::Figure(_))));
}

#[test]
fn figure_and_image_rules_drive_gaps_and_defaults() {
    let mut rules = flow_rules_value();
    rules["figure"] = json!({ "caption_gap": 8, "block_gap": 12 });
    rules["image"] = json!({
        "default_natural_width": 300,
        "default_natural_height": 200,
        "max_display_width": 120
    });
    let image = Image::new("img.png");
    let caption = Paragraph::new(vec![InlineRun::new("Fig. 2")]).with_style_id("figure_caption");
    let group = FigureGroup::new().with_image(image).with_caption(caption);
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::FigureGroup(group)],
        )],
    );
    let flowables = builder_with(rules).build(&document);
    let figure = flowables
        .iter()
        .find_map(|flowable| match flowable {
            Flowable::Figure(figure) => Some(figure),
            _ => None,
        })
        .expect("figure flowable");
    match figure.image() {
        Flowable::Image(image) => {
            assert_eq!(image.natural_width, 300.0);
            assert_eq!(image.natural_height, 200.0);
            assert_eq!(image.display_width, Some(120.0));
            assert_eq!(image.style.margin_top, 12.0);
        }
        other => panic!("expected image part, got {other:?}"),
    }
    match figure.caption() {
        Flowable::Text(caption) => assert_eq!(caption.style.margin_top, 8.0),
        other => panic!("expected caption part, got {other:?}"),
    }
}

#[test]
fn svg_dimensions_and_inline_svg_sources_are_resolved() {
    let svg_path = std::env::temp_dir().join(format!(
        "arrolio-flow-builder-test-{}.svg",
        std::process::id()
    ));
    std::fs::write(
        &svg_path,
        r#"<svg width="100" height="50" viewBox="0 0 100 50"/>"#,
    )
    .expect("svg writes");
    let image = Image::new(svg_path.to_string_lossy().into_owned());
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(Some("S"), Some("1"), 1, vec![Node::Image(image)])],
    );
    let flowables = builder().build(&document);
    let flowable = flowables
        .iter()
        .find_map(|flowable| match flowable {
            Flowable::Image(image) => Some(image),
            _ => None,
        })
        .expect("image flowable");
    assert_eq!(flowable.natural_width, 75.0);
    assert_eq!(flowable.natural_height, 37.5);
    assert_eq!(flowable.display_width, Some(75.0));
    let _ = std::fs::remove_file(&svg_path);

    let inline = Image::new("inline-svg:<svg><rect/></svg>");
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(Some("S"), Some("1"), 1, vec![Node::Image(inline)])],
    );
    let flowables = builder().build(&document);
    let flowable = flowables
        .iter()
        .find_map(|flowable| match flowable {
            Flowable::Image(image) => Some(image),
            _ => None,
        })
        .expect("inline svg image flowable");
    assert_ne!(flowable.src, "inline-svg:<svg><rect/></svg>");
    let written = std::fs::read_to_string(&flowable.src).expect("inline svg file written");
    assert_eq!(written, "<svg><rect/></svg>");
}

#[test]
fn list_flowable_uses_rule_default_markers_and_geometry() {
    let bullet = List::new(vec![
        ListItem::new(vec![Node::Paragraph(paragraph("first"))]),
        ListItem::new(vec![Node::Paragraph(paragraph("second"))]).with_marker("a)"),
    ])
    .with_kind("bullet")
    .with_style_id("list_bullet");
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(Some("S"), Some("1"), 1, vec![Node::List(bullet)])],
    );
    let flowables = builder().build(&document);
    let lists = list_flowables(&flowables);
    assert_eq!(lists.len(), 1);
    assert_eq!(lists[0].items.len(), 2);
    match &lists[0].items[0].marker {
        ListMarker::Text(marker) => assert_eq!(marker, "\u{25A0} "),
        other => panic!("expected text marker, got {other:?}"),
    }
    match &lists[0].items[1].marker {
        ListMarker::Text(marker) => assert_eq!(marker, "a)"),
        other => panic!("expected text marker, got {other:?}"),
    }
    assert_eq!(lists[0].marker_width, 18.0);
    assert_eq!(lists[0].body_indent, 6.0);
}

#[test]
fn list_rules_override_markers_geometry_and_note_nesting() {
    let mut rules = flow_rules_value();
    rules["list"] = json!({
        "marker_scale": 1.0,
        "defaults": { "ordered_marker": "%d)", "bullet_marker": "*" },
        "geometry": {
            "marker_width": 20,
            "marker_indent": 4,
            "body_indent": 8,
            "item_spacing": 3,
            "ordered": { "marker_indent": 0 }
        }
    });
    rules["note"] = json!({
        "list": { "bullet_marker": "-", "marker_indent": 10 }
    });
    let ordered = List::new(vec![
        ListItem::new(vec![Node::Paragraph(paragraph("one"))]),
        ListItem::new(vec![Node::Paragraph(paragraph("two"))]),
    ])
    .with_kind("ordered")
    .with_style_id("list_ordered");
    let nested = List::new(vec![ListItem::new(vec![Node::Paragraph(paragraph(
        "bullet",
    ))])])
    .with_kind("bullet")
    .with_style_id("list_bullet");
    let note = Note::new(vec![Node::List(nested)]).with_label("NOTE");
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::List(ordered), Node::Note(note)],
        )],
    );
    let flowables = builder_with(rules).build(&document);
    let lists = list_flowables(&flowables);
    assert_eq!(lists.len(), 1);
    match &lists[0].items[0].marker {
        ListMarker::Text(marker) => assert_eq!(marker, "1)"),
        other => panic!("expected text marker, got {other:?}"),
    }
    match &lists[0].items[1].marker {
        ListMarker::Text(marker) => assert_eq!(marker, "2)"),
        other => panic!("expected text marker, got {other:?}"),
    }
    assert_eq!(lists[0].marker_indent, 0.0);
    assert_eq!(lists[0].marker_width, 20.0);
    assert_eq!(lists[0].body_indent, 8.0);
    assert_eq!(lists[0].item_spacing, 3.0);
    assert_eq!(lists[0].marker_scale, 1.0);

    let notes = note_flowables(&flowables);
    match &notes[0].body()[0] {
        Flowable::List(list) => {
            match &list.items[0].marker {
                ListMarker::Text(marker) => assert_eq!(marker, "-"),
                other => panic!("expected text marker, got {other:?}"),
            }
            assert_eq!(list.marker_indent, 10.0);
        }
        other => panic!("expected list in note body, got {other:?}"),
    }
}

#[test]
fn heading_number_gap_rule_expands_the_number_title_gap() {
    let mut rules = flow_rules_value();
    rules["heading"] = json!({ "number_gap": { "1": 11.34, "default": 8.5 } });
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("Scope"),
            Some("1"),
            1,
            vec![Node::Paragraph(paragraph("Body"))],
        )],
    );
    let flowables = builder_with(rules).build(&document);
    let headings = heading_flowables(&flowables);
    assert_eq!(headings.len(), 1);
    assert_eq!(headings[0].number_gap, 11.34);
    let runs = &headings[0].text().runs;
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].text, "1");
    assert_eq!(runs[1].text, "\u{200b}\u{200b}");
    assert!(runs[1].character_spacing > 0.0);
    assert_eq!(runs[2].text, "Scope");
}

#[test]
fn paragraph_before_a_table_or_list_keeps_with_next() {
    let list = List::new(vec![ListItem::new(vec![Node::Paragraph(paragraph(
        "item",
    ))])])
    .with_kind("bullet")
    .with_style_id("list_bullet");
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::Paragraph(paragraph("lead-in")), Node::List(list)],
        )],
    );
    let flowables = builder().build(&document);
    let lead = text_flowables(&flowables)
        .into_iter()
        .find(|flowable| text_flowable_string(flowable) == "lead-in")
        .expect("lead paragraph");
    assert!(lead.style.keep_with_next);
    assert_eq!(lead.style.margin_bottom, 10.0);
}

#[test]
fn preformatted_emits_line_runs_with_forced_newlines() {
    let preformatted = Preformatted::new(["line1", "", "line3"]);
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::Preformatted(preformatted)],
        )],
    );
    let flowables = builder().build(&document);
    let pre = text_flowables(&flowables)
        .into_iter()
        .find(|flowable| flowable.style.font_name == "Courier")
        .expect("preformatted flowable");
    let texts: Vec<&str> = pre.runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(texts, vec!["line1", "\n", " ", "\n", "line3"]);
    assert_eq!(pre.style.font_size, 9.0);
}

#[test]
fn table_flowable_gets_caption_runs_style_and_geometry() {
    let mut rules = flow_rules_value();
    rules["table"] = json!({
        "min_row_height": 22,
        "cell_padding": 4,
        "footnote_font_size": 8
    });
    let header = TableRow::new(vec![TableCell::new(vec![Node::Paragraph(paragraph("H"))])]);
    let body = TableRow::new(vec![TableCell::new(vec![Node::Paragraph(paragraph(
        "data",
    ))])]);
    let mut caption_runs = vec![InlineRun::new("Table 1 \u{2014} Cap")];
    caption_runs.push(
        InlineRun::new("n")
            .with_baseline_shift(BaselineShift::Sub)
            .with_font_size_scale(0.7),
    );
    let caption = Paragraph::new(caption_runs).with_style_id("figure_caption");
    let table = Table::new(vec![header], vec![body])
        .with_style_id("table")
        .with_caption(caption);
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::Paragraph(paragraph("lead")), Node::Table(table)],
        )],
    );
    let flowables = builder_with(rules).build(&document);
    let lead = text_flowables(&flowables)
        .into_iter()
        .find(|flowable| text_flowable_string(flowable) == "lead")
        .expect("lead paragraph");
    assert!(lead.style.keep_with_next);
    let table = flowables
        .iter()
        .find_map(|flowable| match flowable {
            Flowable::Table(table) => Some(table),
            _ => None,
        })
        .expect("table flowable");
    assert_eq!(table.min_row_height, 22.0);
    assert_eq!(table.cell_padding, 4.0);
    assert_eq!(table.footnote_font_size, 8.0);
    assert_eq!(table.style.font_size, 10.0);
    assert_eq!(table.table.header.len(), 1);
    assert_eq!(table.table.body.len(), 1);
    assert_eq!(table.table.body[0].cells[0].paragraphs, vec!["data"]);
    let caption_runs = table.caption_runs.as_ref().expect("caption runs");
    assert!(run_text(caption_runs).contains("Table 1 \u{2014} Cap"));
    assert!(caption_runs.iter().any(|run| run.baseline_shift
        == Some(arrolio::textlayout::BaselineShift::Sub)
        && run.font_size_scale == 0.7));
    let caption_style = table.caption_style().clone();
    assert_eq!(caption_style.align, arrolio::common::Alignment::Center);
    assert_eq!(caption_style.font_size, 10.0);
}

#[test]
fn page_bottom_footnotes_emit_markers_only_for_referenced_paragraphs() {
    let footnote = arrolio::content_model::Footnote::new(
        "1",
        vec![Node::Paragraph(paragraph("Footnote body."))],
    )
    .with_id("fn1");
    let referencing = Paragraph::new(vec![InlineRun::new("Body text.")])
        .with_style_id("body")
        .with_footnote_refs(vec!["fn1".to_string()]);
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::Paragraph(referencing)],
        )],
    )
    .with_footnotes(vec![footnote]);

    let mut rules = flow_rules_value();
    rules["page_bottom_footnotes"] = json!(true);
    let flowables = builder_with(rules.clone()).build(&document);
    let markers: Vec<_> = flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::FootnoteMarker(marker) => Some(marker),
            _ => None,
        })
        .collect();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].footnote.id.as_deref(), Some("fn1"));
    assert_eq!(markers[0].footnote.body, vec!["Footnote body.".to_string()]);
    assert_eq!(markers[0].style.font_size, 12.0);

    rules
        .as_object_mut()
        .expect("rules object")
        .remove("page_bottom_footnotes");
    let flowables = builder_with(rules).build(&document);
    assert!(!flowables
        .iter()
        .any(|flowable| matches!(flowable, Flowable::FootnoteMarker(_))));

    let unreferenced = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(Some("S"), Some("1"), 1, Vec::new())],
    )
    .with_footnotes(vec![arrolio::content_model::Footnote::new(
        "1",
        vec![Node::Paragraph(paragraph("Unreferenced."))],
    )
    .with_id("fn1")]);
    let mut rules = flow_rules_value();
    rules["page_bottom_footnotes"] = json!(true);
    let flowables = builder_with(rules).build(&unreferenced);
    assert!(!flowables
        .iter()
        .any(|flowable| matches!(flowable, Flowable::FootnoteMarker(_))));
}

#[test]
fn endnotes_emit_a_sequence_and_note_flowables_when_enabled() {
    let footnotes = vec![
        arrolio::content_model::Footnote::new(
            "1",
            vec![Node::Paragraph(paragraph("First footnote body."))],
        )
        .with_id("fn1"),
        arrolio::content_model::Footnote::new(
            "2",
            vec![Node::Paragraph(paragraph("Second footnote body."))],
        )
        .with_id("fn2"),
    ];
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(Some("Body"), Some("1"), 1, Vec::new())],
    )
    .with_footnotes(footnotes);

    let mut rules = flow_rules_value();
    rules["endnotes"] = json!(true);
    let flowables = builder_with(rules).build(&document);
    assert!(flowables.iter().any(|flowable| matches!(
        flowable,
        Flowable::PageSequence(sequence) if sequence.role == "endnotes"
    )));
    let notes = note_flowables(&flowables);
    assert!(notes.len() >= 2);
    assert_eq!(notes[0].label_text, "1");
    assert_eq!(notes[1].label_text, "2");

    let flowables = builder().build(&document);
    assert!(!notes_after(flowables));
}

fn notes_after(flowables: Vec<Flowable>) -> bool {
    flowables
        .iter()
        .any(|flowable| matches!(flowable, Flowable::PageSequence(sequence) if sequence.role == "endnotes"))
}

#[test]
fn section_page_breaks_follow_rules_and_skip_bibliography_sections() {
    let rules = json!({
        "page_sequences": [{ "role": "body" }],
        "section": { "insert_page_break_before": false, "page_break_before_numbers": ["2"] }
    });
    let body = vec![
        section(
            Some("One"),
            Some("1"),
            1,
            vec![Node::Paragraph(paragraph("a"))],
        ),
        section(
            Some("Two"),
            Some("2"),
            1,
            vec![Node::Paragraph(paragraph("b"))],
        ),
    ];
    let document = Document::new(metadata(&[("docidentifier", "X")]), body);
    let flowables = builder_with(rules.clone()).build(&document);
    let breaks = flowables
        .iter()
        .filter(|flowable| matches!(flowable, Flowable::PageBreak(_)))
        .count();
    assert_eq!(breaks, 1);

    let bib_item =
        BibliographyItem::new(Paragraph::new(vec![InlineRun::new("ref")]).with_style_id("bibitem"))
            .with_tag("[1]");
    let bib_section = section(
        Some("Bibliography"),
        None,
        1,
        vec![Node::BibliographyItem(bib_item)],
    );
    let document = Document::new(
        metadata(&[("docidentifier", "X")]),
        vec![
            section(
                Some("One"),
                Some("1"),
                1,
                vec![Node::Paragraph(paragraph("a"))],
            ),
            bib_section,
        ],
    );
    let rules = json!({
        "page_sequences": [{ "role": "body" }],
        "section": { "insert_page_break_before": true }
    });
    let flowables = builder_with(rules).build(&document);
    assert!(!flowables
        .iter()
        .any(|flowable| matches!(flowable, Flowable::PageBreak(_))));
}

#[test]
fn preface_clause_breaks_apply_between_preface_sections() {
    let mut rules = json!({
        "page_sequences": [{ "role": "preface" }],
        "preface": { "page_break_between_clauses": true }
    });
    let document =
        Document::new(metadata(&[("docidentifier", "X")]), Vec::new()).with_preface(vec![
            section(Some("Foreword"), None, 1, Vec::new()),
            section(Some("Introduction"), None, 1, Vec::new()),
        ]);
    let flowables = builder_with(rules.clone()).build(&document);
    assert_eq!(
        flowables
            .iter()
            .filter(|flowable| matches!(flowable, Flowable::PageBreak(_)))
            .count(),
        1
    );
    rules["preface"]["page_break_between_clauses"] = json!(false);
    let flowables = builder_with(rules).build(&document);
    assert!(!flowables
        .iter()
        .any(|flowable| matches!(flowable, Flowable::PageBreak(_))));
}

#[test]
fn body_sequence_title_template_and_title_block_follow_title_rules() {
    let rules = json!({
        "page_sequences": [{ "role": "body" }],
        "title": { "block_space": 14 }
    });
    let title_block = Paragraph::new(vec![InlineRun::new("Document Title")]);
    let document = Document::new(
        metadata(&[("docidentifier", "X-3")]),
        vec![section(Some("Scope"), Some("1"), 1, Vec::new())],
    )
    .with_title_block(title_block);
    let flowables = builder_with(rules).build(&document);
    let sequence = flowables
        .iter()
        .find_map(|flowable| match flowable {
            Flowable::PageSequence(sequence) => Some(sequence),
            _ => None,
        })
        .expect("sequence start");
    assert_eq!(
        sequence.title_template.as_deref(),
        Some("Part 3 - Document Title")
    );
    match &flowables[1] {
        Flowable::Text(text) => {
            let title: String = text.runs.iter().map(|run| run.text.as_str()).collect();
            assert_eq!(title, "Document Title");
        }
        other => panic!("expected title block flowable, got {other:?}"),
    }
}

#[test]
fn sequence_page_break_after_emits_a_trailing_page_break() {
    let rules = json!({
        "page_sequences": [{ "role": "body", "page_break_after": true }]
    });
    let document = Document::new(
        metadata(&[("docidentifier", "X")]),
        vec![section(Some("Scope"), Some("1"), 1, Vec::new())],
    );
    let flowables = builder_with(rules).build(&document);
    assert!(matches!(flowables.last(), Some(Flowable::PageBreak(_))));
}

#[test]
fn cover_content_conditions_and_interpolation_cover_metadata_and_cover_hash() {
    let document = Document::new(metadata(&[("title_main", "Main Title")]), Vec::new()).with_cover(
        metadata(&[("docidentifier", "COVER-ID"), ("title_part", "Part A")]),
    );
    let flowables = builder().build(&document);
    let texts = joined_text(&flowables);
    assert!(texts.iter().any(|text| text == "COVER-ID"));
    assert!(texts.iter().any(|text| text == "Main Title"));
    assert!(texts.iter().any(|text| text == "Part 1: Part A"));

    let no_part = Document::new(metadata(&[("title_main", "Main Title")]), Vec::new())
        .with_cover(metadata(&[("docidentifier", "COVER-ID")]));
    let flowables = builder().build(&no_part);
    let texts = joined_text(&flowables);
    assert!(!texts.iter().any(|text| text.starts_with("Part 1:")));

    let empty_interpolation = Document::new(BTreeMap::new(), Vec::new());
    let flowables = builder().build(&empty_interpolation);
    let texts = joined_text(&flowables);
    assert!(!texts.iter().any(|text| text.contains("{{")));
}

#[test]
fn inline_runs_carry_baseline_shift_scale_href_and_style_metrics() {
    let run = InlineRun::new("x")
        .with_style_id("strong")
        .with_baseline_shift(BaselineShift::Sup)
        .with_font_size_scale(0.7)
        .with_href("https://example.org");
    let paragraph = Paragraph::new(vec![run])
        .with_style_id("body")
        .with_id("p1");
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::Paragraph(paragraph)],
        )],
    );
    let flowables = builder().build(&document);
    let text = text_flowables(&flowables)
        .into_iter()
        .find(|flowable| text_flowable_string(flowable) == "x")
        .expect("paragraph flowable");
    assert_eq!(text.anchor_id.as_deref(), Some("p1"));
    assert_eq!(text.runs.len(), 1);
    let run = &text.runs[0];
    assert_eq!(run.text, "x");
    assert_eq!(run.font.as_deref(), Some("Helvetica-Bold"));
    assert_eq!(run.font_size, 11.0);
    assert_eq!(run.font_size_scale, 0.7);
    assert_eq!(
        run.baseline_shift,
        Some(arrolio::textlayout::BaselineShift::Sup)
    );
    assert_eq!(run.href.as_deref(), Some("https://example.org"));
}

#[test]
fn standalone_body_paragraph_gets_extra_bottom_margin() {
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::Paragraph(paragraph("direct"))],
        )],
    );
    let flowables = builder().build(&document);
    let text = text_flowables(&flowables)
        .into_iter()
        .find(|flowable| text_flowable_string(flowable) == "direct")
        .expect("paragraph");
    assert_eq!(text.style.margin_bottom, 10.0);

    let nested_note = Note::new(vec![Node::Paragraph(paragraph("in note"))]).with_label("NOTE");
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::Note(nested_note)],
        )],
    );
    let flowables = builder().build(&document);
    let note = note_flowables(&flowables)[0];
    match &note.body()[0] {
        Flowable::Text(text) => assert_eq!(text.style.margin_bottom, 8.0),
        other => panic!("expected text, got {other:?}"),
    }
}

#[test]
fn forced_line_breaks_become_separate_lines() {
    let spec = Loader::load(fixture_path("oiml", "layout_spec.yml").to_str().unwrap()).unwrap();
    let rules_text = std::fs::read_to_string(fixture_path("oiml", "flow_rules.yml")).unwrap();
    let rules = yeptris::from_str::<Value>(&rules_text).unwrap();
    let builder = GenericFlowBuilder::new(spec, rules, None).unwrap();
    let texts = [
        "Bureau International de Métrologie Légale",
        "\n",
        " 11, rue Turgot — 75009 Paris — France",
        "\n",
        " Telephone: 33 (0)1 48 78 12 82",
        "\n",
        " Fax: 33 (0)1 42 82 17 27",
        "\n",
        " E-mail:  ",
        "\n",
        " Internet: www.oiml.org",
    ];
    let runs: Vec<InlineRun> = texts.iter().map(|t| InlineRun::new(*t)).collect();
    let para = Paragraph::new(runs).with_style_id("body");
    let document = make_document(
        metadata(&[("docidentifier", "X")]),
        vec![section(
            Some("S"),
            Some("1"),
            1,
            vec![Node::Paragraph(para)],
        )],
    );
    let flowables = builder.build(&document);
    let mut checked = false;
    for f in &flowables {
        if let Flowable::Text(t) = f {
            if !t.runs.iter().any(|r| r.text.contains("Bureau")) {
                continue;
            }
            let lines = t.laid_out(450.0);
            assert_eq!(lines.len(), 6);
            checked = true;
        }
    }
    assert!(checked, "address paragraph flowable not found");
}
