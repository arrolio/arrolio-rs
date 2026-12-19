use std::collections::BTreeMap;

use arrolio::embedded_block_extractor::{
    Element, ElementMapping, EmbeddedBlockExtractor, Rules, SECTION_NAMES,
};

fn rules() -> Rules {
    let mut element_mapping = BTreeMap::new();
    element_mapping.insert("note".to_string(), ElementMapping::new("note"));
    element_mapping.insert("example".to_string(), ElementMapping::new("example"));
    element_mapping.insert("p".to_string(), ElementMapping::new("paragraph"));
    Rules {
        element_mapping,
        block_level_elements: Some(vec![
            "note".to_string(),
            "example".to_string(),
            "table".to_string(),
        ]),
    }
}

fn converters() -> BTreeMap<String, String> {
    let mut converters = BTreeMap::new();
    converters.insert("note".to_string(), "convert_note".to_string());
    converters.insert("example".to_string(), "convert_example".to_string());
    converters
}

#[test]
fn returns_empty_when_no_block_elements_are_nested() {
    let extractor = EmbeddedBlockExtractor::new(rules(), converters());
    let element = Element::parse("<p>just text</p>").expect("XML parses");
    let results: Vec<String> = extractor.extract(&element, |_, _, _| Vec::new());
    assert!(results.is_empty());
}

#[test]
fn finds_note_nested_inside_paragraph() {
    let extractor = EmbeddedBlockExtractor::new(rules(), converters());
    let element = Element::parse("<p>text before<note><p>note body</p></note>text after</p>")
        .expect("XML parses");
    let mut calls: Vec<(String, String)> = Vec::new();
    let results = extractor.extract(&element, |converter, descendant, mapping| {
        calls.push((converter.clone(), descendant.name.clone()));
        assert_eq!(mapping.content_type.as_deref(), Some("note"));
        vec![descendant.name.clone()]
    });
    assert!(calls.contains(&("convert_note".to_string(), "note".to_string())));
    assert_eq!(results, vec!["note".to_string()]);
}

#[test]
fn does_not_find_notes_inside_section_elements() {
    let extractor = EmbeddedBlockExtractor::new(rules(), converters());
    let element = Element::parse("<p>text<clause><note><p>inner</p></note></clause></p>")
        .expect("XML parses");
    let mut calls: Vec<String> = Vec::new();
    let results = extractor.extract(&element, |_converter, descendant, _mapping| {
        calls.push(descendant.name.clone());
        vec![descendant.name.clone()]
    });
    assert!(!calls.contains(&"note".to_string()));
    assert!(results.is_empty());
    assert_eq!(SECTION_NAMES.len(), 5);
}

#[test]
fn handles_nil_block_level_elements_in_rules() {
    let extractor = EmbeddedBlockExtractor::new(Rules::default(), converters());
    let element = Element::parse("<p>text</p>").expect("XML parses");
    let results: Vec<String> = extractor.extract(&element, |_, _, _| Vec::new());
    assert!(results.is_empty());
}

#[test]
fn accumulates_multiple_nested_blocks_in_document_order() {
    let extractor = EmbeddedBlockExtractor::new(rules(), converters());
    let element = Element::parse(
        "<p><note><p>a</p></note><example><p>b</p></example><note><p>c</p></note></p>",
    )
    .expect("XML parses");
    let results = extractor.extract(&element, |_, descendant, _| vec![descendant.name.clone()]);
    assert_eq!(
        results,
        vec![
            "note".to_string(),
            "example".to_string(),
            "note".to_string()
        ]
    );
}

#[test]
fn skips_blocks_inside_every_section_name() {
    let extractor = EmbeddedBlockExtractor::new(rules(), converters());
    for section in SECTION_NAMES {
        let xml = format!("<p><{section}><note><p>inner</p></note></{section}></p>");
        let element = Element::parse(&xml).expect("XML parses");
        let results = extractor.extract(&element, |_, descendant, _| vec![descendant.name.clone()]);
        assert!(results.is_empty(), "note inside {section} must be skipped");
    }
}

#[test]
fn rejects_malformed_xml() {
    assert!(Element::parse("<p>").is_err());
    let empty = Element::new("p").with_child(Element::new("note"));
    assert_eq!(empty.name, "p");
    assert_eq!(empty.children.len(), 1);
}
