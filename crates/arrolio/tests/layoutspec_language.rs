#[path = "common/schema.rs"]
mod schema;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use arrolio::common::{
    Alignment, BoxEdges, CharacterGrid, DecorationKind, FontStyle, FontWeight, HierarchyLevel,
    HierarchySchema, Keep, Length, LengthUnit, Numbering, Size, Space, Style, WritingMode,
};
use arrolio::language::{parse_layoutspec, print_layoutspec};
use arrolio::layoutspec::{
    BookmarkSpec, Collision, ColumnRule, Columns, ContentTypeSpec, CounterSpec, Flow, Generated,
    LaneKind, LaneOrientation, LaneSpec, Layer, LayoutSpec, Margins, PageMaster, PageSize,
    PageSizeName, PublicationSpec, RegionSide, RegionSpec, Rule, Selector, StreamSpec,
    StreamTarget, StringSetSpec, TargetSpec,
};
use arrolio::ModelError;

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn fixture(model: &str, name: &str) -> String {
    fs::read_to_string(schemas_dir().join("fixtures").join(model).join(name))
        .unwrap_or_else(|err| panic!("fixture {model}/{name} readable: {err}"))
}

fn json_map(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    value
        .as_object()
        .cloned()
        .unwrap_or_else(|| panic!("test fixture value is an object"))
}

fn selector(text: &str) -> Selector {
    text.parse()
        .unwrap_or_else(|err| panic!("selector `{text}` parses: {err}"))
}

fn empty_spec(page_masters: BTreeMap<String, PageMaster>) -> LayoutSpec {
    LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters,
        styles: None,
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: None,
        layers: None,
        hierarchy: None,
        publication: None,
    }
}

#[test]
fn layoutspec_language_round_trips_minimal_fixture() {
    let json = fixture("layoutspec", "valid-minimal.json");
    let spec: LayoutSpec = serde_json::from_str(&json).expect("fixture deserializes");
    let text = print_layoutspec(&spec).expect("prints");
    assert!(text.starts_with("layoutspec \"0.1.0\" {\n"));
    assert!(text.contains("page_masters:"));
    assert!(text.contains("character_grid: grid(11.0, 18.0, 40, 30)"));
    assert!(text.contains("flow: \"running:header\""));
    assert!(text.contains("selector: \"heading:nth(2),caption\""));

    let parsed = parse_layoutspec(&text).expect("parses");
    assert_eq!(parsed, spec);

    let printed_again = print_layoutspec(&parsed).expect("reprints");
    assert_eq!(
        printed_again, text,
        "printing is canonical and deterministic"
    );
}

#[test]
fn layoutspec_language_parses_a_handwritten_minimal_document() {
    let text = r#"
# a minimal layout specification
layoutspec "0.1.0" {
  page_masters: {
    body: {
      size: A4
      margins: 72
      regions: {
        body: {name: "body", side: body, extent: 451.28, alignment: justify}
      }
    }
  }
  styles: {body: {font: "Times-Roman", size: 11, leading: 14, align: justify}}
  streams: [{flow: body, target: "body"}]
}
"#;
    let spec = parse_layoutspec(text).expect("parses");
    assert_eq!(spec.schema, "arrolio.layoutspec");
    assert_eq!(spec.schema_version, "0.1.0");
    let master = &spec.page_masters["body"];
    assert_eq!(master.size, PageSize::Named(PageSizeName::A4));
    assert_eq!(master.margins, Margins::Single(Length::Integer(72)));
    let region = &master.regions["body"];
    assert_eq!(region.name, "body");
    assert_eq!(region.side, Some(RegionSide::Body));
    assert_eq!(region.extent, Some(Length::Float(451.28)));
    assert_eq!(region.alignment, Some(Alignment::Justify));
    let style = &spec.styles.as_ref().expect("styles")["body"];
    assert_eq!(style.font.as_deref(), Some("Times-Roman"));
    assert_eq!(style.size, Some(Length::Integer(11)));
    assert_eq!(style.leading, Some(Length::Integer(14)));
    assert_eq!(style.align, Some(Alignment::Justify));
    let stream = &spec.streams.as_ref().expect("streams")[0];
    assert_eq!(stream.flow, Flow::Body);
    assert_eq!(stream.target, StreamTarget::Name("body".to_string()));

    let printed = print_layoutspec(&spec).expect("prints");
    assert_eq!(parse_layoutspec(&printed).expect("reparses"), spec);
}

#[test]
fn layoutspec_language_parses_constructor_calls_and_bare_words() {
    let text = r#"
layoutspec "0.1.0" {
  page_masters: {
    han: {
      size: size(210.0, 297.0)
      margins: {top: 10.0, bottom: 10.0, start: 12.0, end: 12.0}
      regions: {
        body: {name: "body", side: body}
        annotation: {name: "annotation", side: annotation, extent: {value: 10.0, unit: mm}}
      }
      character_grid: grid(18.0, 27.0, 25, 20)
    }
  }
}
"#;
    let spec = parse_layoutspec(text).expect("parses");
    let master = &spec.page_masters["han"];
    assert_eq!(
        master.size,
        PageSize::Custom(Size {
            width: 210.0,
            height: 297.0
        })
    );
    assert_eq!(
        master.margins,
        Margins::Edges(BoxEdges {
            top: Some(Length::Float(10.0)),
            right: None,
            bottom: Some(Length::Float(10.0)),
            left: None,
            start: Some(Length::Float(12.0)),
            end: Some(Length::Float(12.0)),
        })
    );
    assert_eq!(
        master.regions["annotation"].extent,
        Some(Length::WithUnit {
            value: 10.0,
            unit: LengthUnit::Mm,
        })
    );
    assert_eq!(master.regions["body"].side, Some(RegionSide::Body));
    assert_eq!(
        master.character_grid,
        Some(CharacterGrid {
            char_pitch: 18.0,
            line_pitch: 27.0,
            chars_per_line: 25,
            lines_per_page: 20,
        })
    );

    let printed = print_layoutspec(&spec).expect("prints");
    assert!(printed.contains("size: size(210.0, 297.0)"));
    assert!(printed.contains("character_grid: grid(18.0, 27.0, 25, 20)"));
    assert_eq!(parse_layoutspec(&printed).expect("reparses"), spec);
}

fn magazine_spec() -> LayoutSpec {
    let mut regions = BTreeMap::new();
    regions.insert(
        "body".to_string(),
        RegionSpec {
            name: "body".to_string(),
            side: Some(RegionSide::Body),
            extent: None,
            margin: None,
            alignment: Some(Alignment::Justify),
        },
    );
    regions.insert(
        "header".to_string(),
        RegionSpec {
            name: "header".to_string(),
            side: Some(RegionSide::Header),
            extent: Some(Length::Float(24.0)),
            margin: None,
            alignment: Some(Alignment::Left),
        },
    );
    regions.insert(
        "footnote".to_string(),
        RegionSpec {
            name: "footnote".to_string(),
            side: Some(RegionSide::Footnote),
            extent: Some(Length::Float(60.0)),
            margin: None,
            alignment: Some(Alignment::Left),
        },
    );

    let mut masters = BTreeMap::new();
    masters.insert(
        "body".to_string(),
        PageMaster {
            size: PageSize::Named(PageSizeName::A4),
            margins: Margins::Edges(BoxEdges {
                top: Some(Length::Float(72.0)),
                right: Some(Length::Float(54.0)),
                bottom: Some(Length::Float(72.0)),
                left: Some(Length::Float(54.0)),
                start: None,
                end: None,
            }),
            bleed: Some(Margins::Single(Length::Integer(0))),
            regions,
            columns: Some(Columns {
                count: 2,
                gap: Some(Length::Integer(18)),
                width: None,
                rule: Some(ColumnRule {
                    width: Some(Length::Float(0.5)),
                    color: Some("#000000".to_string()),
                    style: Some("solid".to_string()),
                }),
            }),
            character_grid: None,
            furniture: None,
        },
    );
    masters.insert(
        "cover".to_string(),
        PageMaster {
            size: PageSize::Named(PageSizeName::A4),
            margins: Margins::Single(Length::Integer(36)),
            bleed: None,
            regions: BTreeMap::from([(
                "body".to_string(),
                RegionSpec {
                    name: "body".to_string(),
                    side: Some(RegionSide::Body),
                    extent: None,
                    margin: None,
                    alignment: Some(Alignment::Center),
                },
            )]),
            columns: Some(Columns {
                count: 1,
                gap: None,
                width: None,
                rule: None,
            }),
            character_grid: None,
            furniture: None,
        },
    );

    let mut styles = BTreeMap::new();
    styles.insert(
        "body".to_string(),
        Style {
            font: Some("Times-Roman".to_string()),
            size: Some(Length::Float(11.0)),
            leading: Some(Length::Float(14.0)),
            align: Some(Alignment::Justify),
            ..Style::default()
        },
    );
    styles.insert(
        "heading".to_string(),
        Style {
            font: Some("Times-Bold".to_string()),
            size: Some(Length::Float(20.0)),
            leading: Some(Length::Float(24.0)),
            font_weight: Some(FontWeight::Number(700.0)),
            align: Some(Alignment::Center),
            space: Some(Space {
                before: Some(Length::Float(12.0)),
                after: Some(Length::Float(6.0)),
            }),
            keep: Some(Keep {
                with_next: Some(true),
                together: None,
                first: None,
                last: None,
                widows: None,
                orphans: None,
            }),
            ..Style::default()
        },
    );
    styles.insert(
        "byline".to_string(),
        Style {
            font: Some("Times-Italic".to_string()),
            size: Some(Length::Float(10.0)),
            font_style: Some(FontStyle::Italic),
            color: Some("#444444".to_string()),
            ..Style::default()
        },
    );
    styles.insert(
        "caption".to_string(),
        Style {
            font: Some("Helvetica".to_string()),
            size: Some(Length::Float(9.0)),
            align: Some(Alignment::Left),
            ..Style::default()
        },
    );
    styles.insert(
        "note".to_string(),
        Style {
            font: Some("Helvetica".to_string()),
            size: Some(Length::Float(8.0)),
            ..Style::default()
        },
    );

    let rules = vec![
        Rule {
            selector: selector("heading:first"),
            style: Style {
                font: Some("Times-Bold".to_string()),
                size: Some(Length::Float(20.0)),
                ..Style::default()
            },
        },
        Rule {
            selector: selector("paragraph:left"),
            style: Style {
                indent: Some(arrolio::common::Indent::Length(Length::Float(12.0))),
                ..Style::default()
            },
        },
        Rule {
            selector: selector("caption:nth(2), note:right"),
            style: Style {
                size: Some(Length::Float(8.0)),
                ..Style::default()
            },
        },
    ];

    let streams = vec![
        StreamSpec {
            flow: Flow::Body,
            target: StreamTarget::Chain(vec!["body".to_string()]),
        },
        StreamSpec {
            flow: Flow::Footnote,
            target: StreamTarget::Chain(vec!["footnote".to_string()]),
        },
        StreamSpec {
            flow: Flow::Running("header".to_string()),
            target: StreamTarget::Name("header".to_string()),
        },
        StreamSpec {
            flow: Flow::Float,
            target: StreamTarget::Chain(vec!["body".to_string(), "footnote".to_string()]),
        },
    ];

    let mut annotation_lanes = BTreeMap::new();
    annotation_lanes.insert(
        "margin".to_string(),
        LaneSpec {
            lane: LaneKind::Margin,
            size_ratio: Some(0.25),
            gap: Some(Length::Float(12.0)),
            orientation: Some(LaneOrientation::Auto),
            collision: Some(Collision::Shift),
            allow_break: Some(true),
        },
    );

    let generated = Generated {
        counters: Some(vec![CounterSpec {
            name: "page".to_string(),
            style: Some("decimal".to_string()),
            initial: Some(1),
        }]),
        string_set: Some(vec![StringSetSpec {
            name: "section-title".to_string(),
            selector: selector("heading"),
            value: Some("content".to_string()),
        }]),
        targets: Some(vec![TargetSpec {
            name: "page-ref".to_string(),
            selector: selector("heading"),
            extra: json_map(serde_json::json!({"format": "decimal"})),
        }]),
        bookmarks: Some(vec![BookmarkSpec {
            selector: selector("heading"),
            level: Some(1),
            label: Some("Section".to_string()),
        }]),
        index: Some(json_map(serde_json::json!({"title": "Index"}))),
        extra: json_map(serde_json::json!({"custom": true})),
    };

    let layers = vec![
        Layer {
            id: "layer-main".to_string(),
            name: Some("Main".to_string()),
            default: Some(true),
            conditions: None,
        },
        Layer {
            id: "layer-notes".to_string(),
            name: Some("Notes".to_string()),
            default: Some(false),
            conditions: Some(vec!["note".to_string()]),
        },
    ];

    let hierarchy = HierarchySchema {
        levels: vec![
            HierarchyLevel {
                name: "part".to_string(),
                label: Some("Part".to_string()),
                numbering: Some(Numbering::Text("roman".to_string())),
                prefix: Some("Part ".to_string()),
                suffix: None,
                toc: Some(true),
                page_template: Some("cover".to_string()),
                style: Some("heading".to_string()),
            },
            HierarchyLevel {
                name: "section".to_string(),
                label: Some("Section".to_string()),
                numbering: Some(Numbering::Structured(json_map(serde_json::json!({
                    "style": "decimal",
                    "sep": ".",
                })))),
                prefix: None,
                suffix: Some(".".to_string()),
                toc: Some(true),
                page_template: None,
                style: None,
            },
        ],
    };

    let publication = PublicationSpec {
        title: Some("Arrolio Monthly".to_string()),
        issn: Some("1234-5678".to_string()),
        languages: Some(vec!["en".to_string(), "fr".to_string()]),
        content_types: Some(vec![
            ContentTypeSpec::Name("article".to_string()),
            ContentTypeSpec::Detailed {
                kind: "column".to_string(),
                label: None,
                requires_title: None,
                requires_byline: None,
                toc: None,
                aliases: None,
                page_template: Some("column".to_string()),
                columns: None,
                spans: None,
                extra: json_map(serde_json::json!({"color": "accent"})),
            },
        ]),
        templates: Some(json_map(serde_json::json!({
            "article": {"page_master": "body"},
        }))),
        toc: Some(json_map(serde_json::json!({"depth": 3}))),
        extra: json_map(serde_json::json!({"issue": "2026-01"})),
    };

    LayoutSpec {
        styles: Some(styles),
        rules: Some(rules),
        streams: Some(streams),
        annotation_lanes: Some(annotation_lanes),
        generated: Some(generated),
        layers: Some(layers),
        hierarchy: Some(hierarchy),
        publication: Some(publication),
        ..empty_spec(masters)
    }
}

#[test]
fn layoutspec_language_round_trips_magazine_layout() {
    let spec = magazine_spec();
    let text = print_layoutspec(&spec).expect("prints");
    assert!(text.contains("\"heading:first\""));
    assert!(text.contains("\"paragraph:left\""));
    assert!(text.contains("\"caption:nth(2),note:right\""));
    assert!(text.contains("\"running:header\""));
    assert!(text.contains("publication:"));
    assert!(text.contains("hierarchy:"));

    let parsed = parse_layoutspec(&text).expect("parses");
    assert_eq!(parsed, spec);
    assert_eq!(print_layoutspec(&parsed).expect("reprints"), text);
    schema::validate("layoutspec", &serde_json::to_value(&parsed).expect("json"))
        .expect("magazine layout validates against the LayoutSpec schema");
}

fn han_spec() -> LayoutSpec {
    let mut regions = BTreeMap::new();
    regions.insert(
        "body".to_string(),
        RegionSpec {
            name: "body".to_string(),
            side: Some(RegionSide::Body),
            extent: None,
            margin: None,
            alignment: Some(Alignment::Justify),
        },
    );
    regions.insert(
        "annotation".to_string(),
        RegionSpec {
            name: "annotation".to_string(),
            side: Some(RegionSide::Annotation),
            extent: Some(Length::Float(40.0)),
            margin: None,
            alignment: Some(Alignment::Top),
        },
    );
    let mut masters = BTreeMap::new();
    masters.insert(
        "han".to_string(),
        PageMaster {
            size: PageSize::Custom(Size {
                width: 595.0,
                height: 841.0,
            }),
            margins: Margins::Edges(BoxEdges {
                top: Some(Length::Float(54.0)),
                right: Some(Length::Float(40.0)),
                bottom: Some(Length::Float(54.0)),
                left: Some(Length::Float(40.0)),
                start: None,
                end: None,
            }),
            bleed: None,
            regions,
            columns: Some(Columns {
                count: 1,
                gap: None,
                width: None,
                rule: None,
            }),
            character_grid: Some(CharacterGrid {
                char_pitch: 18.0,
                line_pitch: 27.0,
                chars_per_line: 25,
                lines_per_page: 20,
            }),
            furniture: None,
        },
    );

    let mut styles = BTreeMap::new();
    styles.insert(
        "han-body".to_string(),
        Style {
            font: Some("Noto Serif CJK SC".to_string()),
            size: Some(Length::Float(18.0)),
            leading: Some(Length::Float(27.0)),
            writing_mode: Some(WritingMode::TbRl),
            ..Style::default()
        },
    );
    styles.insert(
        "emphasis".to_string(),
        Style {
            font: Some("Noto Serif CJK SC".to_string()),
            size: Some(Length::Float(12.0)),
            decoration: Some(DecorationKind::EmphasisDot),
            ..Style::default()
        },
    );
    styles.insert(
        "side-line".to_string(),
        Style {
            font: Some("Noto Serif CJK SC".to_string()),
            size: Some(Length::Float(12.0)),
            decoration: Some(DecorationKind::SideLine),
            ..Style::default()
        },
    );

    let rules = vec![
        Rule {
            selector: selector("hanzi:first"),
            style: Style {
                decoration: Some(DecorationKind::EmphasisDot),
                ..Style::default()
            },
        },
        Rule {
            selector: selector("annotation:left"),
            style: Style {
                decoration: Some(DecorationKind::SideLine),
                ..Style::default()
            },
        },
    ];

    let lane = |lane: LaneKind| LaneSpec {
        lane,
        size_ratio: None,
        gap: None,
        orientation: None,
        collision: None,
        allow_break: None,
    };
    let mut annotation_lanes = BTreeMap::new();
    annotation_lanes.insert(
        "over".to_string(),
        LaneSpec {
            lane: LaneKind::Over,
            size_ratio: Some(0.5),
            gap: Some(Length::Float(3.0)),
            orientation: Some(LaneOrientation::Upright),
            collision: Some(Collision::Stack),
            allow_break: Some(false),
        },
    );
    annotation_lanes.insert("under".to_string(), lane(LaneKind::Under));
    annotation_lanes.insert(
        "inline_after".to_string(),
        LaneSpec {
            lane: LaneKind::InlineAfter,
            size_ratio: Some(0.4),
            gap: None,
            orientation: None,
            collision: Some(Collision::Overlap),
            allow_break: None,
        },
    );
    annotation_lanes.insert("margin".to_string(), lane(LaneKind::Margin));
    annotation_lanes.insert("marks".to_string(), lane(LaneKind::Marks));
    annotation_lanes.insert(
        "interlinear".to_string(),
        LaneSpec {
            lane: LaneKind::Interlinear,
            size_ratio: Some(0.35),
            gap: Some(Length::Float(1.0)),
            orientation: Some(LaneOrientation::Auto),
            collision: Some(Collision::Drop),
            allow_break: Some(true),
        },
    );
    annotation_lanes.insert("marker".to_string(), lane(LaneKind::Marker));
    annotation_lanes.insert(
        "side-line".to_string(),
        LaneSpec {
            lane: LaneKind::SideLine,
            size_ratio: Some(0.3),
            gap: Some(Length::Float(6.0)),
            orientation: Some(LaneOrientation::Rotated),
            collision: Some(Collision::Shift),
            allow_break: Some(true),
        },
    );
    annotation_lanes.insert("annotation".to_string(), lane(LaneKind::Annotation));

    let generated = Generated {
        counters: None,
        string_set: None,
        targets: None,
        bookmarks: Some(vec![BookmarkSpec {
            selector: selector("heading"),
            level: Some(2),
            label: None,
        }]),
        index: None,
        extra: serde_json::Map::new(),
    };

    let layers = vec![Layer {
        id: "layer-commentary".to_string(),
        name: Some("Commentary".to_string()),
        default: Some(true),
        conditions: Some(vec!["commentary".to_string()]),
    }];

    LayoutSpec {
        styles: Some(styles),
        rules: Some(rules),
        streams: None,
        annotation_lanes: Some(annotation_lanes),
        generated: Some(generated),
        layers: Some(layers),
        hierarchy: Some(HierarchySchema {
            levels: vec![HierarchyLevel {
                name: "juan".to_string(),
                label: Some("卷".to_string()),
                numbering: None,
                prefix: None,
                suffix: None,
                toc: Some(true),
                page_template: None,
                style: Some("han-body".to_string()),
            }],
        }),
        ..empty_spec(masters)
    }
}

#[test]
fn layoutspec_language_round_trips_han_layout() {
    let spec = han_spec();
    let text = print_layoutspec(&spec).expect("prints");
    assert!(text.contains("character_grid: grid(18.0, 27.0, 25, 20)"));
    assert!(text.contains("\"side-line\""));
    assert!(text.contains("emphasis-dot"));
    assert!(text.contains("tb_rl"));

    let parsed = parse_layoutspec(&text).expect("parses");
    assert_eq!(parsed, spec);
    assert_eq!(print_layoutspec(&parsed).expect("reprints"), text);

    let lanes = parsed.annotation_lanes.as_ref().expect("lanes");
    assert_eq!(lanes.len(), 9);
    assert_eq!(lanes["over"].lane, LaneKind::Over);
    assert_eq!(lanes["side-line"].lane, LaneKind::SideLine);
    assert_eq!(lanes["interlinear"].lane, LaneKind::Interlinear);
    assert_eq!(
        lanes["side-line"].orientation,
        Some(LaneOrientation::Rotated)
    );

    schema::validate("layoutspec", &serde_json::to_value(&parsed).expect("json"))
        .expect("Han layout validates against the LayoutSpec schema");
}

const DOCUMENTED_EXAMPLE: &str = r##"
layoutspec "0.1.0" {
  page_masters: {
    body: {
      size: A4
      margins: {top: 72, right: 72, bottom: 72, left: 72}
      bleed: 0
      regions: {
        body: {name: "body", side: body, extent: 451.28, alignment: justify}
        footnote: {name: "footnote", side: body, extent: 100, alignment: left}
      }
      columns: {count: 2, gap: 18, rule: {width: 0.5, color: "#000000", style: "solid"}}
      character_grid: grid(11.0, 18.0, 40, 30)
    }
  }
  styles: {
    body: {font: "Times-Roman", size: 11, leading: 14, align: justify}
    heading: {font: "Times-Bold", size: 14, decoration: underline}
  }
  rules: [
    {selector: "paragraph:first", style: {font: "Times-Roman", size: 11}}
    {selector: "heading:nth(2), caption", style: {font: "Times-Bold", size: 14}}
  ]
  streams: [
    {flow: body, target: ["body"]}
    {flow: footnote, target: ["footnote"]}
    {flow: "running:header", target: "body"}
  ]
  annotation_lanes: {
    pron: {lane: over, size_ratio: 0.5, gap: 1, orientation: upright, collision: stack, allow_break: false}
  }
  generated: {
    counters: [{name: "page", style: "decimal"}]
    string_set: [{name: "section-title", selector: heading}]
    targets: [{name: "page-ref", selector: heading, format: "decimal"}]
    bookmarks: [{selector: heading, level: 1}]
  }
  layers: [{id: "layer-main", name: "Main", default: true}]
  hierarchy: {levels: [{name: "part", toc: true}, {name: "chapter", numbering: "roman", toc: true}]}
  publication: {
    title: "Example Bulletin"
    languages: ["en", "fr"]
    content_types: ["article", {kind: "column", page_template: "column"}]
    templates: {article: {page_master: "body"}}
  }
}
"##;

#[test]
fn layoutspec_language_parses_the_documented_example() {
    let spec = parse_layoutspec(DOCUMENTED_EXAMPLE).expect("documented example parses");
    assert_eq!(spec.page_masters.len(), 1);
    let master = &spec.page_masters["body"];
    assert_eq!(master.columns.as_ref().expect("columns").count, 2);
    assert_eq!(
        master.character_grid,
        Some(CharacterGrid {
            char_pitch: 11.0,
            line_pitch: 18.0,
            chars_per_line: 40,
            lines_per_page: 30,
        })
    );
    assert_eq!(spec.rules.as_ref().expect("rules").len(), 2);
    assert_eq!(spec.streams.as_ref().expect("streams").len(), 3);
    assert_eq!(
        spec.annotation_lanes.as_ref().expect("lanes")["pron"].lane,
        LaneKind::Over
    );
    let generated = spec.generated.as_ref().expect("generated");
    assert_eq!(generated.counters.as_ref().expect("counters").len(), 1);
    assert_eq!(generated.bookmarks.as_ref().expect("bookmarks").len(), 1);
    assert_eq!(spec.layers.as_ref().expect("layers").len(), 1);
    assert_eq!(spec.hierarchy.as_ref().expect("hierarchy").levels.len(), 2);
    let publication = spec.publication.as_ref().expect("publication");
    assert_eq!(publication.languages.as_ref().expect("languages").len(), 2);
    assert_eq!(publication.content_types.as_ref().expect("types").len(), 2);

    let printed = print_layoutspec(&spec).expect("prints");
    assert_eq!(
        parse_layoutspec(&printed).expect("reparses"),
        spec,
        "documented example round-trips"
    );
    schema::validate("layoutspec", &serde_json::to_value(&spec).expect("json"))
        .expect("documented example validates against the LayoutSpec schema");
}

#[test]
fn layoutspec_language_preserves_open_extra_fields() {
    let text = r#"
layoutspec "0.1.0" {
  page_masters: {
    body: {
      size: A4
      margins: 72
      regions: {body: {name: "body"}}
    }
  }
  styles: {body: {font: "Times-Roman", custom-property: 3}}
  generated: {
    targets: [{name: "ref", selector: heading, format: "decimal"}]
    custom: {anything: true}
  }
  publication: {title: "T", imprint: "Arrolio"}
}
"#;
    let spec = parse_layoutspec(text).expect("parses");
    assert_eq!(
        spec.styles.as_ref().expect("styles")["body"]
            .extra
            .get("custom-property"),
        Some(&serde_json::json!(3))
    );
    let generated = spec.generated.as_ref().expect("generated");
    assert_eq!(
        generated.extra.get("custom"),
        Some(&serde_json::json!({"anything": true}))
    );
    assert_eq!(
        generated.targets.as_ref().expect("targets")[0]
            .extra
            .get("format"),
        Some(&serde_json::json!("decimal"))
    );
    assert_eq!(
        spec.publication
            .as_ref()
            .expect("publication")
            .extra
            .get("imprint"),
        Some(&serde_json::json!("Arrolio"))
    );

    let printed = print_layoutspec(&spec).expect("prints");
    assert_eq!(parse_layoutspec(&printed).expect("reparses"), spec);
}

#[test]
fn layoutspec_language_reports_typed_errors() {
    let wrong_dialect = parse_layoutspec("psm \"0.1.0\" {}\n").unwrap_err();
    match wrong_dialect {
        ModelError::Language { message, .. } => {
            assert!(message.contains("layoutspec"), "{message}");
            assert!(message.contains("psm"), "{message}");
        }
        other => panic!("expected language error, got {other:?}"),
    }

    let malformed = parse_layoutspec("layoutspec \"0.1.0\" {\n  page_masters: {\n").unwrap_err();
    match malformed {
        ModelError::Language {
            line,
            column,
            message,
        } => {
            assert!(line >= 1);
            assert!(column >= 1);
            assert!(message.contains("layoutspec"), "{message}");
        }
        other => panic!("expected language error, got {other:?}"),
    }

    let empty = parse_layoutspec("layoutspec \"0.1.0\" {}\n").unwrap_err();
    assert!(matches!(empty, ModelError::Language { .. }));
    assert!(empty.to_string().contains("page_masters"));

    let unknown_root =
        parse_layoutspec("layoutspec \"0.1.0\" {\n  page_masters: {}\n  bogus: 1\n}\n")
            .unwrap_err();
    assert!(matches!(unknown_root, ModelError::Language { .. }));
    assert!(unknown_root.to_string().contains("bogus"));

    let unknown_nested = parse_layoutspec(
        "layoutspec \"0.1.0\" {\n  page_masters: {\n    body: {\n      size: A4\n      margins: 72\n      regions: {body: {name: \"body\"}}\n      bogus: true\n    }\n  }\n}\n",
    )
    .unwrap_err();
    assert!(matches!(unknown_nested, ModelError::Language { .. }));
    assert!(unknown_nested.to_string().contains("bogus"));

    let invalid_selector = parse_layoutspec(
        "layoutspec \"0.1.0\" {\n  page_masters: {\n    body: {size: A4, margins: 72, regions: {body: {name: \"body\"}}}\n  }\n  rules: [{selector: \"paragraph:hover\", style: {size: 11}}]\n}\n",
    )
    .unwrap_err();
    assert!(matches!(invalid_selector, ModelError::Language { .. }));
    assert!(invalid_selector.to_string().contains("paragraph:hover"));

    let unknown_constructor = parse_layoutspec(
        "layoutspec \"0.1.0\" {\n  page_masters: {\n    body: {size: A4, margins: 72, regions: {body: {name: \"body\"}}, character_grid: blob(1, 2, 3, 4)}\n  }\n}\n",
    )
    .unwrap_err();
    assert!(matches!(unknown_constructor, ModelError::Language { .. }));
    assert!(unknown_constructor.to_string().contains("blob"));

    let unknown_form = parse_layoutspec(
        "layoutspec \"0.1.0\" {\n  page_masters: {\n    body: {size: A4, margins: 72, regions: {body: {name: \"body\"}}}\n  }\n  styles: {body: mystery { x: 1 }}\n}\n",
    )
    .unwrap_err();
    assert!(matches!(unknown_form, ModelError::Language { .. }));
    assert!(unknown_form.to_string().contains("mystery"));

    let unknown_style_field = parse_layoutspec(
        "layoutspec \"0.1.0\" {\n  page_masters: {\n    body: {size: A4, margins: 72, regions: {body: {name: \"body\"}}}\n  }\n  styles: {body: {keep: {bogus: true}}}\n}\n",
    )
    .unwrap_err();
    assert!(matches!(unknown_style_field, ModelError::Language { .. }));
    assert!(unknown_style_field.to_string().contains("bogus"));
}

#[test]
fn layoutspec_language_round_trips_minimal_fixture_through_schema() {
    let json = fixture("layoutspec", "valid-minimal.json");
    let spec: LayoutSpec = serde_json::from_str(&json).expect("fixture deserializes");
    let parsed = parse_layoutspec(&print_layoutspec(&spec).expect("prints")).expect("parses");
    schema::validate("layoutspec", &serde_json::to_value(&parsed).expect("json"))
        .expect("parsed LayoutSpec validates against the schema");
}
