use std::collections::BTreeMap;

use arrolio::style::{Definition, Loader, Registry, StyleValue};

fn attrs<const N: usize>(pairs: [(&str, StyleValue); N]) -> BTreeMap<String, StyleValue> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

#[test]
fn applies_defaults_to_every_property() {
    let style = Definition::new();
    assert_eq!(style.font_name, "Helvetica");
    assert_eq!(style.font_size, 12.0);
    assert_eq!(style.line_spacing, 1.2);
    assert_eq!(style.align, "left");
    assert_eq!(style.valign, "top");
    assert_eq!(style.line_break, "greedy");
    assert!(!style.keep_together);
    assert!(!style.page_break_before);
    assert!(!style.page_break_after);
    assert!(!style.keep_with_next);
    assert!(!style.underline);
    assert_eq!(style.margin_top, 0.0);
    assert_eq!(style.margin_right, 0.0);
    assert_eq!(style.margin_bottom, 0.0);
    assert_eq!(style.margin_left, 0.0);
    assert_eq!(style.padding_top, 0.0);
    assert_eq!(style.padding_right, 0.0);
    assert_eq!(style.padding_bottom, 0.0);
    assert_eq!(style.padding_left, 0.0);
    assert_eq!(style.character_spacing, 0.0);
    assert_eq!(style.word_spacing, 0.0);
    assert_eq!(style.widows, 1);
    assert_eq!(style.orphans, 1);
    assert_eq!(style.parent, None);
    assert_eq!(style.fill_color, None);
    assert_eq!(style.stroke_color, None);
    assert_eq!(style.text_transform, None);
    assert_eq!(style.space_before(), 0.0);
    assert_eq!(style.space_after(), 0.0);
}

#[test]
fn merges_overrides_into_a_new_instance_via_with() {
    let base = Definition::from_pairs([
        ("font_name", StyleValue::from("Times-Roman")),
        ("font_size", StyleValue::from(11_i64)),
    ]);
    let bigger = base.with([("font_size", StyleValue::from(18_i64))]);
    assert_eq!(bigger.font_size, 18.0);
    assert_eq!(bigger.font_name, "Times-Roman");
    assert_eq!(base.font_size, 11.0);
}

#[test]
fn compares_by_value() {
    let a = Definition::from_pairs([
        ("font_name", StyleValue::from("Helvetica")),
        ("font_size", StyleValue::from(12_i64)),
    ]);
    let b = Definition::from_pairs([
        ("font_name", StyleValue::from("Helvetica")),
        ("font_size", StyleValue::from(12_i64)),
    ]);
    assert_eq!(a, b);
    assert_eq!(a.to_map(), b.to_map());
}

#[test]
fn accepts_truthy_spellings_for_boolean_fields() {
    let style = Definition::from_pairs([
        ("keep_together", StyleValue::from("always")),
        ("page_break_before", StyleValue::from("true")),
        ("keep_with_next", StyleValue::from(true)),
        ("page_break_after", StyleValue::from(2_i64)),
    ]);
    assert!(style.keep_together);
    assert!(style.page_break_before);
    assert!(style.keep_with_next);
    assert!(style.page_break_after);

    let falsy = Definition::from_pairs([
        ("keep_together", StyleValue::from(0_i64)),
        ("page_break_before", StyleValue::from(-1_i64)),
        ("page_break_after", StyleValue::from("false")),
        ("underline", StyleValue::from(false)),
    ]);
    assert!(!falsy.keep_together);
    assert!(!falsy.page_break_before);
    assert!(!falsy.page_break_after);
    assert!(!falsy.underline);
}

#[test]
fn coerces_numeric_and_symbol_like_values() {
    let style = Definition::from_pairs([
        ("font_size", StyleValue::from("18")),
        ("line_spacing", StyleValue::from(1.5_f64)),
        ("margin_top", StyleValue::from(8_i64)),
        ("widows", StyleValue::from("3")),
        ("orphans", StyleValue::from(2.9_f64)),
        ("align", StyleValue::from("justify")),
        ("line_break", StyleValue::from("knuth_plass")),
    ]);
    assert_eq!(style.font_size, 18.0);
    assert_eq!(style.line_spacing, 1.5);
    assert_eq!(style.margin_top, 8.0);
    assert_eq!(style.widows, 3);
    assert_eq!(style.orphans, 2);
    assert_eq!(style.align, "justify");
    assert_eq!(style.line_break, "knuth_plass");
}

#[test]
fn registry_resolves_a_registered_name_to_its_definition() {
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "body".to_string(),
        attrs([
            ("font_name", StyleValue::from("Times-Roman")),
            ("font_size", StyleValue::from(11_i64)),
        ]),
    );
    let registry = Registry::new(overrides);
    let resolved = registry.resolve("body");
    assert_eq!(resolved.font_name, "Times-Roman");
    assert_eq!(resolved.font_size, 11.0);
}

#[test]
fn registry_inherits_parent_properties_when_child_omits_them() {
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "body".to_string(),
        attrs([
            ("font_name", StyleValue::from("Times-Roman")),
            ("font_size", StyleValue::from(11_i64)),
            ("align", StyleValue::from("justify")),
        ]),
    );
    overrides.insert(
        "heading_1".to_string(),
        attrs([
            ("parent", StyleValue::from("body")),
            ("font_name", StyleValue::from("Times-Bold")),
            ("font_size", StyleValue::from(18_i64)),
        ]),
    );
    let registry = Registry::new(overrides);
    let heading = registry.resolve("heading_1");
    assert_eq!(heading.font_name, "Times-Bold");
    assert_eq!(heading.font_size, 18.0);
    assert_eq!(heading.align, "justify");
    assert_eq!(registry.resolve("body").align, "justify");
}

#[test]
fn registry_returns_fallback_for_unknown_names() {
    let registry = Registry::new(BTreeMap::new());
    let fallback = Definition::from_pairs([("font_name", StyleValue::from("Courier"))]);
    let resolved = registry.resolve_with_fallback("nonexistent", fallback);
    assert_eq!(resolved.font_name, "Courier");
    assert_eq!(registry.resolve("nonexistent"), Definition::new());
}

#[test]
fn registry_protects_against_parent_cycles() {
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "a".to_string(),
        attrs([
            ("parent", StyleValue::from("b")),
            ("font_name", StyleValue::from("Times-Bold")),
        ]),
    );
    overrides.insert(
        "b".to_string(),
        attrs([
            ("parent", StyleValue::from("a")),
            ("font_size", StyleValue::from(20_i64)),
        ]),
    );
    let registry = Registry::new(overrides);
    let resolved = registry.resolve("a");
    assert_eq!(resolved.font_name, "Times-Bold");
    assert_eq!(resolved.font_size, 20.0);
    assert_eq!(resolved.parent, None);
}

#[test]
fn registry_exposes_names_keys_and_raw_overrides() {
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "body".to_string(),
        attrs([("font_name", "Times-Roman".into())]),
    );
    let mut registry = Registry::new(overrides);
    registry.register(
        "heading_1",
        attrs([
            ("parent", "body".into()),
            ("font_size", StyleValue::from(18_i64)),
        ]),
    );
    assert_eq!(
        registry.names(),
        vec!["body".to_string(), "heading_1".to_string()]
    );
    assert!(registry.contains_key("body"));
    assert!(!registry.contains_key("missing"));
    assert_eq!(
        registry.get("body").and_then(|map| map.get("font_name")),
        Some(&StyleValue::from("Times-Roman"))
    );
    assert_eq!(registry.overrides().len(), 2);
}

#[test]
fn loader_loads_from_a_yaml_string() {
    let registry = Loader::load(
        "body:\n  font_name: Times-Roman\n  font_size: 11\nheading_1:\n  parent: body\n  font_name: Times-Bold\n  font_size: 18\n",
    )
    .expect("YAML loads");
    assert_eq!(registry.resolve("heading_1").font_name, "Times-Bold");
    assert_eq!(registry.resolve("heading_1").font_size, 18.0);
    assert_eq!(
        registry.resolve("heading_1").align,
        registry.resolve("body").align
    );
    let empty = Loader::load("").expect("empty YAML loads");
    assert!(empty.names().is_empty());
    let comments_only = Loader::load("# just a comment\n").expect("comment-only YAML loads");
    assert!(comments_only.names().is_empty());
}

#[test]
fn loader_load_value_accepts_registry_overrides_map() {
    let value = serde_json::json!({
        "body": {"font_name": "Helvetica", "keep_together": "always"}
    });
    let registry = Loader::load_value(&value);
    assert_eq!(registry.resolve("body").font_name, "Helvetica");
    assert!(registry.resolve("body").keep_together);
}

#[test]
fn parses_and_round_trips_run_decoration_attributes() {
    let style = Definition::from_pairs([
        ("overline", StyleValue::from(true)),
        ("emphasis_dot", StyleValue::from("true")),
        ("wavy", StyleValue::from(true)),
        ("side_line", StyleValue::from("left")),
    ]);
    assert!(style.overline);
    assert!(style.emphasis_dot);
    assert!(style.wavy);
    assert_eq!(style.side_line.as_deref(), Some("left"));
    let map = style.to_map();
    assert_eq!(map.get("overline"), Some(&StyleValue::Bool(true)));
    assert_eq!(map.get("emphasis_dot"), Some(&StyleValue::Bool(true)));
    assert_eq!(map.get("wavy"), Some(&StyleValue::Bool(true)));
    assert_eq!(
        map.get("side_line"),
        Some(&StyleValue::Str("left".to_string()))
    );
    assert_eq!(Definition::from_map(&map), style);

    let with = style.with([("side_line", StyleValue::from(true))]);
    assert_eq!(with.side_line.as_deref(), Some("under"));
    assert!(with.overline);
    let vertical = Definition::from_pairs([("side_line", StyleValue::from("vertical"))]);
    assert_eq!(vertical.side_line.as_deref(), Some("left"));

    let default = Definition::new();
    assert!(!default.overline);
    assert!(!default.emphasis_dot);
    assert!(!default.wavy);
    assert_eq!(default.side_line, None);
    let falsy = Definition::from_pairs([
        ("side_line", StyleValue::from("false")),
        ("overline", StyleValue::from(false)),
    ]);
    assert_eq!(falsy.side_line, None);
    assert!(!falsy.overline);
    let bool_off = Definition::from_pairs([("side_line", StyleValue::from(false))]);
    assert_eq!(bool_off.side_line, None);
}
