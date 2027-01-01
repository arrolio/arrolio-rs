//! Frame/story document model tests: round-trip, validation, style
//! inheritance, threading/overrides and PSM/PPS layout integration.

use arrolio::common::{Point, Rect};
use arrolio::error::ModelError;
use arrolio::frame_document::{
    Affine, AnchoredItem, Bookmark, CellStyle, CharacterStyle, Color, Condition, CrossReference,
    DocumentMetadata, DocumentPreferences, FrameDocument, FrameGrid, Gradient, GradientKind,
    GradientStop, Hyperlink, Inline, Layer, Leading, Note, NoteKind, NoteRef, ObjectStyle, Page,
    PageItem, PageMargins, PageNumberStyle, Paragraph, ParagraphStyle, ParentPageOverride,
    ParentSpread, PathGeometry, PathSegment, Section, Spread, SpreadParentRef, Story,
    StructureRole, Swatch, Table, TableCell, TableRow, TableRowType, TableStyle, TextAlign,
    TextWrap, Variable, VariableKind, VerticalJustification,
};

fn bounds(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn page(id: &str, name: &str) -> Page {
    Page {
        id: id.to_string(),
        name: name.to_string(),
        bounds: bounds(0.0, 0.0, 595.276, 841.89),
        margins: PageMargins::default(),
        master_page: None,
    }
}

fn text_frame(id: &str, story: &str, next: Option<&str>, prev: Option<&str>) -> PageItem {
    PageItem::TextFrame {
        id: id.to_string(),
        story_id: Some(story.to_string()),
        bounds: bounds(40.0, 40.0, 500.0, 700.0),
        transform: Affine::identity(),
        previous_frame: prev.map(str::to_string),
        next_frame: next.map(str::to_string),
        columns: Some(1),
        inset: None,
        vertical_justification: VerticalJustification::Top,
        first_baseline_offset: 12.0,
        text_wrap: TextWrap::default(),
        frame_grid: Some(FrameGrid {
            baseline_start: 12.0,
            baseline_division: 12.0,
            baseline_grid_shown: false,
            character_grid_size: Some(12.0),
            character_grid_shown: false,
        }),
        fill_color: None,
        stroke_color: Some("black".to_string()),
        layer_id: Some("layer1".to_string()),
        conditions: vec!["web".to_string()],
    }
}

fn sample_document() -> FrameDocument {
    let mut document = FrameDocument::new();
    document.metadata = DocumentMetadata {
        title: Some("Frame sample".to_string()),
        author: Some("Arrolio".to_string()),
        description: Some("Dual-mode model fixture".to_string()),
        language: Some("en".to_string()),
    };
    document.preferences = DocumentPreferences {
        page_width: 595.276,
        page_height: 841.89,
        facing_pages: true,
        pages_per_spread: 2,
    };
    document.layers = vec![Layer {
        id: "layer1".to_string(),
        name: "Text".to_string(),
        visible: true,
        locked: false,
        printable: true,
        conditions: vec!["web".to_string()],
    }];
    document.conditions = vec![Condition {
        id: "web".to_string(),
        name: "Web".to_string(),
        visible: true,
        printable: true,
    }];
    document.swatches = vec![
        Swatch {
            id: "black".to_string(),
            name: "Black".to_string(),
            color: Color::Rgb {
                r: 0.0,
                g: 0.0,
                b: 0.0,
            },
        },
        Swatch {
            id: "paper".to_string(),
            name: "Paper".to_string(),
            color: Color::None,
        },
    ];
    document.gradients = vec![Gradient {
        id: "grad1".to_string(),
        name: "Fade".to_string(),
        kind: GradientKind::Linear,
        stops: vec![
            GradientStop {
                position: 0.0,
                color_id: "black".to_string(),
                opacity: 1.0,
            },
            GradientStop {
                position: 1.0,
                color_id: "paper".to_string(),
                opacity: 0.25,
            },
        ],
    }];
    document.paragraph_styles = vec![
        ParagraphStyle {
            id: "body".to_string(),
            name: "Body".to_string(),
            font_family: Some("Times-Roman".to_string()),
            point_size: Some(11.0),
            leading: Some(Leading::Fixed(13.2)),
            justification: Some(TextAlign::Justify),
            space_after: Some(6.0),
            hyphenate: Some(true),
            fill_color: Some("black".to_string()),
            ..ParagraphStyle::default()
        },
        ParagraphStyle {
            id: "heading".to_string(),
            name: "Heading".to_string(),
            based_on: Some("body".to_string()),
            font_family: Some("Times-Bold".to_string()),
            point_size: Some(16.0),
            justification: Some(TextAlign::Left),
            keep_with_next: Some(true),
            ..ParagraphStyle::default()
        },
    ];
    document.character_styles = vec![
        CharacterStyle {
            id: "emph".to_string(),
            name: "Emphasis".to_string(),
            font_family: Some("Times-Bold".to_string()),
            underline: Some(true),
            fill_color: Some("black".to_string()),
            ..CharacterStyle::default()
        },
        CharacterStyle {
            id: "emph-strong".to_string(),
            name: "Strong emphasis".to_string(),
            based_on: Some("emph".to_string()),
            point_size: Some(11.0),
            ..CharacterStyle::default()
        },
    ];
    document.object_styles = vec![ObjectStyle {
        id: "box".to_string(),
        name: "Box".to_string(),
        fill_color: Some("paper".to_string()),
        stroke_color: Some("black".to_string()),
        stroke_weight: Some(0.5),
        opacity: Some(1.0),
        ..ObjectStyle::default()
    }];
    document.table_styles = vec![TableStyle {
        id: "tbl".to_string(),
        name: "Table".to_string(),
        body_cell_style: Some("cell".to_string()),
        border_stroke_color: Some("black".to_string()),
        border_stroke_weight: Some(0.25),
        ..TableStyle::default()
    }];
    document.cell_styles = vec![CellStyle {
        id: "cell".to_string(),
        name: "Cell".to_string(),
        fill_color: Some("paper".to_string()),
        vertical_justification: Some(VerticalJustification::Top),
        insets: Some([2.0, 2.0, 2.0, 2.0]),
        ..CellStyle::default()
    }];

    document.parent_spreads = vec![ParentSpread {
        id: "parent-a".to_string(),
        name: "A-Parent".to_string(),
        pages: vec![page("parent-p1", "A-P1")],
        items: vec![PageItem::Shape {
            id: "parent-shape".to_string(),
            bounds: bounds(10.0, 10.0, 100.0, 50.0),
            transform: Affine::translate(5.0, 5.0),
            path: PathGeometry {
                segments: vec![
                    PathSegment::MoveTo {
                        to: Point { x: 0.0, y: 0.0 },
                    },
                    PathSegment::LineTo {
                        to: Point { x: 100.0, y: 0.0 },
                    },
                    PathSegment::Close,
                ],
            },
            fill_color: Some("paper".to_string()),
            stroke_color: Some("black".to_string()),
            stroke_weight: 0.5,
            text_wrap: TextWrap::default(),
            layer_id: Some("layer1".to_string()),
            conditions: vec!["web".to_string()],
        }],
    }];
    document.spreads = vec![Spread {
        id: "spread1".to_string(),
        name: "Spread 1".to_string(),
        pages: vec![page("p1", "1"), page("p2", "2")],
        items: vec![
            text_frame("frame1", "story1", Some("frame2"), None),
            text_frame("frame2", "story1", None, Some("frame1")),
        ],
        parent: Some(SpreadParentRef {
            parent_spread_id: "parent-a".to_string(),
            page_overrides: vec![ParentPageOverride {
                parent_page_id: "parent-p1".to_string(),
                page_id: "p1".to_string(),
            }],
        }),
    }];
    document.stories = vec![Story {
        id: "story1".to_string(),
        paragraphs: vec![
            Paragraph {
                style_id: Some("heading".to_string()),
                inlines: vec![Inline::Text {
                    text: "Threaded heading".to_string(),
                    style_id: Some("emph-strong".to_string()),
                }],
            },
            Paragraph {
                style_id: Some("body".to_string()),
                inlines: vec![
                    Inline::Text {
                        text: "Hello frame".to_string(),
                        style_id: None,
                    },
                    Inline::Break,
                    Inline::Text {
                        text: "with a note".to_string(),
                        style_id: Some("emph".to_string()),
                    },
                    Inline::NoteRef(NoteRef {
                        note_id: "fn1".to_string(),
                    }),
                    Inline::AnchoredItemRef {
                        anchored_id: "anchor1".to_string(),
                    },
                ],
            },
        ],
        notes: vec![Note {
            id: "fn1".to_string(),
            kind: NoteKind::Footnote,
            marker: Some("1".to_string()),
            paragraphs: vec![Paragraph {
                style_id: Some("body".to_string()),
                inlines: vec![Inline::Text {
                    text: "Footnote body.".to_string(),
                    style_id: None,
                }],
            }],
        }],
        anchored_items: vec![AnchoredItem {
            id: "anchor1".to_string(),
            inline_position: false,
            item: Box::new(PageItem::Image {
                id: "image1".to_string(),
                bounds: bounds(0.0, 0.0, 20.0, 20.0),
                transform: Affine::identity(),
                asset_uri: "assets/figure.png".to_string(),
                alt: Some("Figure".to_string()),
                text_wrap: TextWrap::default(),
                layer_id: Some("layer1".to_string()),
                conditions: vec!["web".to_string()],
            }),
        }],
    }];
    document.sections = vec![Section {
        id: "sec1".to_string(),
        name: "Main".to_string(),
        page_start: Some("p1".to_string()),
        page_ids: vec!["p1".to_string(), "p2".to_string()],
        page_number_start: Some(1),
        page_number_style: PageNumberStyle::Arabic,
        marker: Some("MAIN".to_string()),
        continue_numbering: false,
    }];
    document.variables = vec![Variable {
        id: "var1".to_string(),
        name: "RunningTitle".to_string(),
        kind: VariableKind::RunningHeader,
        value: "Frame sample".to_string(),
    }];
    document.cross_references = vec![CrossReference {
        id: "xref1".to_string(),
        name: "See figure".to_string(),
        source: "p1".to_string(),
        target: "image1".to_string(),
        format: Some("page".to_string()),
    }];
    document.hyperlinks = vec![Hyperlink {
        id: "link1".to_string(),
        name: "Example".to_string(),
        source: "p1".to_string(),
        destination: "https://example.test".to_string(),
    }];
    document.bookmarks = vec![Bookmark {
        id: "bookmark1".to_string(),
        name: "Heading".to_string(),
        destination: "p1".to_string(),
        level: 1,
    }];
    document.structure_roles = vec![StructureRole {
        id: "role1".to_string(),
        role: "P".to_string(),
        target: "story1".to_string(),
        alt: None,
    }];
    document
}

#[test]
fn frame_document_round_trips_canonically() {
    let document = sample_document();
    document.validate().expect("valid document");
    let first = document.to_canonical_json().expect("canonical JSON");
    let second = document.to_canonical_json().expect("canonical JSON again");
    assert_eq!(first, second, "canonical serialization is deterministic");
    assert!(first.contains("\"schema\": \"arrolio.frame_document\""));
    let parsed = FrameDocument::from_json(&first).expect("round-trip parses");
    assert_eq!(parsed, document);
    assert_eq!(parsed.to_canonical_json().unwrap(), first);
}

#[test]
fn style_inheritance_resolves_based_on_chains() {
    let document = sample_document();
    let heading = document
        .resolve_paragraph_style("heading")
        .expect("heading resolves");
    assert_eq!(heading.font_family, "Times-Bold");
    assert_eq!(heading.point_size, 16.0);
    assert_eq!(heading.justification, TextAlign::Left);
    // Inherited from `body`.
    assert_eq!(heading.leading, Leading::Fixed(13.2));
    assert_eq!(heading.space_after, 6.0);
    assert!(heading.hyphenate);
    assert!(heading.keep_with_next);
    assert_eq!(heading.fill_color.as_deref(), Some("black"));

    let character = document
        .resolve_character_style("emph-strong")
        .expect("character resolves");
    assert_eq!(character.font_family.as_deref(), Some("Times-Bold"));
    assert_eq!(character.underline, Some(true));
    assert_eq!(character.point_size, Some(11.0));

    assert!(matches!(
        document.resolve_paragraph_style("missing"),
        Err(ModelError::Validation(_))
    ));
    let styles = document.common_styles().expect("common styles");
    assert!(styles.contains_key("body"));
    assert!(styles.contains_key("heading"));
}

#[test]
fn validation_rejects_cycles_bad_references_and_geometry() {
    let mut document = sample_document();
    document.paragraph_styles[0].based_on = Some("heading".to_string());
    assert!(matches!(
        document.validate(),
        Err(ModelError::Validation(message)) if message.contains("cycle")
    ));
    document.paragraph_styles[0].based_on = None;

    let mut document = sample_document();
    let Some(PageItem::TextFrame { next_frame, .. }) = document.spreads[0]
        .items
        .iter_mut()
        .find(|item| item.id() == "frame2")
    else {
        panic!("frame2");
    };
    *next_frame = Some("missing-frame".to_string());
    assert!(matches!(
        document.validate(),
        Err(ModelError::Validation(message)) if message.contains("missing-frame")
    ));

    let mut document = sample_document();
    let Some(PageItem::TextFrame { next_frame, .. }) = document.spreads[0]
        .items
        .iter_mut()
        .find(|item| item.id() == "frame1")
    else {
        panic!("frame1");
    };
    *next_frame = Some("frame1".to_string());
    assert!(document.validate().is_err());

    let mut document = sample_document();
    document.spreads[0].pages[0].bounds.width = -1.0;
    assert!(matches!(
        document.validate(),
        Err(ModelError::Validation(_))
    ));

    let mut document = sample_document();
    document.stories[0].paragraphs[1]
        .inlines
        .push(Inline::NoteRef(NoteRef {
            note_id: "missing-note".to_string(),
        }));
    assert!(matches!(
        document.validate(),
        Err(ModelError::Validation(message)) if message.contains("missing-note")
    ));

    let mut document = sample_document();
    document.spreads[0].parent = Some(SpreadParentRef {
        parent_spread_id: "parent-a".to_string(),
        page_overrides: vec![ParentPageOverride {
            parent_page_id: "missing-parent-page".to_string(),
            page_id: "p1".to_string(),
        }],
    });
    assert!(matches!(
        document.validate(),
        Err(ModelError::Validation(message)) if message.contains("override")
    ));

    let mut document = sample_document();
    document.swatches[0].color = Color::Rgb {
        r: 1.5,
        g: 0.0,
        b: 0.0,
    };
    assert!(matches!(
        document.validate(),
        Err(ModelError::Validation(_))
    ));

    let mut document = sample_document();
    document.stories[0].id = "story2".to_string();
    assert!(matches!(
        document.validate(),
        Err(ModelError::Validation(message)) if message.contains("unknown story")
    ));
}

#[test]
fn table_and_anchored_model_validates() {
    let mut document = sample_document();
    let table = Table {
        id: "table1".to_string(),
        style_id: Some("tbl".to_string()),
        column_widths: vec![120.0, 120.0],
        rows: vec![TableRow {
            row_type: TableRowType::Header,
            min_height: Some(14.0),
            cells: vec![
                TableCell {
                    row_span: 1,
                    column_span: 1,
                    style_id: Some("cell".to_string()),
                    paragraphs: vec![Paragraph {
                        style_id: Some("body".to_string()),
                        inlines: vec![Inline::Text {
                            text: "Header".to_string(),
                            style_id: None,
                        }],
                    }],
                    fill_color: Some("paper".to_string()),
                },
                TableCell {
                    row_span: 1,
                    column_span: 1,
                    style_id: Some("cell".to_string()),
                    paragraphs: vec![Paragraph::default()],
                    fill_color: None,
                },
            ],
        }],
    };
    document.stories[0].paragraphs.push(Paragraph {
        style_id: Some("body".to_string()),
        inlines: vec![Inline::Table(table)],
    });
    document.validate().expect("table model validates");
    let json = document.to_canonical_json().expect("serializes");
    let parsed = FrameDocument::from_json(&json).expect("parses");
    assert!(parsed.stories[0].paragraphs[2]
        .inlines
        .iter()
        .any(|inline| matches!(
            inline,
            Inline::Table(table) if table.id == "table1"
        )));
}

#[test]
fn story_layouts_through_the_shared_psm_pps_pipeline() {
    let mut document = FrameDocument::new();
    document.layers = vec![Layer {
        id: "layer1".to_string(),
        name: "Text".to_string(),
        visible: true,
        locked: false,
        printable: true,
        conditions: Vec::new(),
    }];
    document.conditions = vec![Condition {
        id: "web".to_string(),
        name: "Web".to_string(),
        visible: true,
        printable: true,
    }];
    document.swatches = vec![Swatch {
        id: "black".to_string(),
        name: "Black".to_string(),
        color: Color::Rgb {
            r: 0.0,
            g: 0.0,
            b: 0.0,
        },
    }];
    document.paragraph_styles = vec![
        ParagraphStyle {
            id: "body".to_string(),
            name: "Body".to_string(),
            font_family: Some("Times-Roman".to_string()),
            point_size: Some(11.0),
            justification: Some(TextAlign::Left),
            ..ParagraphStyle::default()
        },
        ParagraphStyle {
            id: "heading".to_string(),
            name: "Heading".to_string(),
            based_on: Some("body".to_string()),
            font_family: Some("Times-Bold".to_string()),
            point_size: Some(16.0),
            ..ParagraphStyle::default()
        },
    ];
    document.spreads = vec![Spread {
        id: "spread".to_string(),
        name: "Spread".to_string(),
        pages: vec![page("p1", "1")],
        items: vec![text_frame("frame1", "story", None, None)],
        parent: None,
    }];
    document.stories = vec![Story {
        id: "story".to_string(),
        paragraphs: vec![
            Paragraph {
                style_id: Some("heading".to_string()),
                inlines: vec![Inline::Text {
                    text: "Frame title".to_string(),
                    style_id: None,
                }],
            },
            Paragraph {
                style_id: Some("body".to_string()),
                inlines: vec![
                    Inline::Text {
                        text: "First line".to_string(),
                        style_id: None,
                    },
                    Inline::Break,
                    Inline::Text {
                        text: "Second line".to_string(),
                        style_id: None,
                    },
                ],
            },
        ],
        notes: Vec::new(),
        anchored_items: Vec::new(),
    }];
    let (psm, pps) = document.layout_story("story").expect("story lays out");
    assert_eq!(psm.pages.len(), pps.len());
    assert!(!pps.is_empty());
    assert_eq!(psm.document.title, "Frame document");
    let text: String = psm
        .pages
        .iter()
        .flat_map(|page| page.regions.iter())
        .flat_map(|region| region.items.iter())
        .filter_map(|item| match item {
            arrolio::psm::BoxItem::TextBlock(block) => Some(
                block
                    .lines
                    .iter()
                    .flat_map(|line| line.items.iter())
                    .filter_map(|run| match run {
                        arrolio::psm::Run::TextRun(text) => text.text.clone(),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect();
    assert!(text.contains("Frame title"), "{text}");
    assert!(text.contains("First line"), "{text}");
    assert!(text.contains("Second line"), "{text}");

    let (psm_again, _) = document.layout_story("story").expect("deterministic");
    assert_eq!(psm, psm_again);
    assert!(matches!(
        document.layout_story("missing"),
        Err(ModelError::Validation(_))
    ));
}
