use std::fs;
use std::path::PathBuf;

use arrolio::common::{CharacterGrid, ImageRef, PathCommand, PathOp, Point, Rect, Size, Style};
use arrolio::language::{parse_pps, parse_psm, print_pps, print_psm};
use arrolio::pps::{
    AnnotationOpKind, AnnotationTarget, DrawBody, ImageDraw, Op, PagePresentation, PathDraw,
    ShapeDraw, ShapeKind,
};
use arrolio::psm::{
    BoxItem, Group, Image, ImageRun, InlineBox, Line, LineKind, Path, PathRun, Run, StructChild,
    Table, TableCell, TableRow, TextBlock, TextRun,
};
use arrolio::ModelError;

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn fixture(model: &str, name: &str) -> String {
    fs::read_to_string(schemas_dir().join("fixtures").join(model).join(name))
        .unwrap_or_else(|err| panic!("fixture {model}/{name} readable: {err}"))
}

fn rect() -> Rect {
    Rect {
        x: 1.5,
        y: 2.5,
        width: 30.0,
        height: 12.0,
    }
}

#[test]
fn psm_language_round_trips_fixture() {
    let json = fixture("psm", "valid-minimal.json");
    let document = serde_json::from_str(&json).expect("fixture deserializes");
    let text = print_psm(&document).expect("prints");
    let parsed = parse_psm(&text).expect("parses");
    assert_eq!(parsed, document);

    let printed_again = print_psm(&parsed).expect("reprints");
    assert_eq!(
        printed_again, text,
        "printing is canonical and deterministic"
    );
    assert!(text.starts_with("psm \"0.1.0\" {\n"));
    assert!(text.contains("text_block {"));
    assert!(text.contains("text_run {"));
    assert!(text.contains("rect("));
}

#[test]
fn psm_language_accepts_comments() {
    let json = fixture("psm", "valid-minimal.json");
    let document: arrolio::psm::LayoutDocument = serde_json::from_str(&json).unwrap();
    let text = print_psm(&document).unwrap();
    let annotated = format!("# leading comment\n// another comment\n{text}");
    assert_eq!(parse_psm(&annotated).unwrap(), document);
}

#[test]
fn psm_language_covers_every_box_kind() {
    let json = fixture("psm", "valid-minimal.json");
    let mut document: arrolio::psm::LayoutDocument = serde_json::from_str(&json).unwrap();
    let region_rect = document.pages[0].regions[0].rect;

    let image_ref = ImageRef {
        resource: "assets/fig.png".to_string(),
        alt: Some("Figure".to_string()),
        width: Some(100.0),
        height: Some(50.0),
    };
    let path = vec![
        PathCommand {
            op: PathOp::M,
            points: Some(vec![[0.0, 0.0]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[10.0, 0.0]]),
        },
        PathCommand {
            op: PathOp::C,
            points: Some(vec![[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]]),
        },
        PathCommand {
            op: PathOp::Q,
            points: Some(vec![[1.0, 2.0], [3.0, 4.0]]),
        },
        PathCommand {
            op: PathOp::Z,
            points: None,
        },
    ];

    let inner_block = TextBlock {
        id: "inline-child".to_string(),
        role: None,
        rect: rect(),
        lines: Vec::new(),
        style: None,
        character_grid: None,
        layer: None,
    };
    let inline_box = InlineBox {
        id: "inline-1".to_string(),
        rect: rect(),
        children: Some(vec![BoxItem::TextBlock(inner_block)]),
        style: Some(Style {
            font: Some("Times-Roman".to_string()),
            background_color: Some("#eeeeee".to_string()),
            ..Default::default()
        }),
    };
    let line_with_runs = Line {
        kind: LineKind::Line,
        id: "line-runs".to_string(),
        baseline: Point { x: 10.0, y: 20.0 },
        size: Size {
            width: 50.0,
            height: 12.0,
        },
        items: vec![
            Run::TextRun(TextRun {
                id: "run-text".to_string(),
                font: "Times-Roman".to_string(),
                size: 11.0,
                text: Some("text".to_string()),
                glyphs: Some(vec![116, 101]),
                advances: Some(vec![5.0, 4.5]),
                offsets: Some(vec![Point { x: 0.0, y: 0.0 }]),
                direction: arrolio::psm::TextDirection::Ltr,
                orientation: arrolio::psm::Orientation::Upright,
                style: None,
                decorations: None,
            }),
            Run::InlineBox(inline_box),
            Run::PathRun(PathRun {
                id: "path-run-1".to_string(),
                rect: Some(rect()),
                path: path.clone(),
                style: None,
            }),
            Run::ImageRun(ImageRun {
                id: "image-run-1".to_string(),
                rect: rect(),
                image: image_ref.clone(),
            }),
        ],
        align: Some(arrolio::common::Alignment::Right),
    };

    let items = &mut document.pages[0].regions[0].items;
    if let BoxItem::TextBlock(block) = &mut items[0] {
        block.character_grid = Some(CharacterGrid {
            char_pitch: 11.0,
            line_pitch: 18.0,
            chars_per_line: 40,
            lines_per_page: 30,
        });
    }
    items.push(BoxItem::Line(line_with_runs));
    items.push(BoxItem::TextRun(TextRun {
        id: "top-run".to_string(),
        font: "Helvetica".to_string(),
        size: 9.0,
        text: Some("top".to_string()),
        glyphs: None,
        advances: None,
        offsets: None,
        direction: arrolio::psm::TextDirection::Rtl,
        orientation: arrolio::psm::Orientation::Rotated,
        style: None,
        decorations: None,
    }));
    items.push(BoxItem::Image(Image {
        id: "image-1".to_string(),
        role: Some("figure".to_string()),
        rect: rect(),
        image: image_ref,
        style: None,
    }));
    items.push(BoxItem::Path(Path {
        id: "path-1".to_string(),
        role: None,
        rect: Some(rect()),
        path,
        style: Some(Style {
            color: Some("#000000".to_string()),
            ..Default::default()
        }),
    }));
    items.push(BoxItem::Table(Table {
        id: "table-1".to_string(),
        role: None,
        rect: rect(),
        rows: vec![TableRow {
            id: "row-1".to_string(),
            cells: vec![TableCell {
                id: "cell-1".to_string(),
                rect: rect(),
                items: Some(Vec::new()),
                colspan: Some(2),
                rowspan: None,
            }],
        }],
        style: None,
    }));
    items.push(BoxItem::Group(Group {
        id: "group-1".to_string(),
        role: None,
        rect: region_rect,
        children: Vec::new(),
        style: None,
    }));

    let text = print_psm(&document).expect("prints");
    let parsed = parse_psm(&text).expect("parses");
    assert_eq!(parsed, document);
    assert_eq!(print_psm(&parsed).unwrap(), text);
    assert!(text.contains("image {"));
    assert!(text.contains("path {"));
    assert!(text.contains("inline_box {"));
    assert!(text.contains("group {"));
    assert!(text.contains("table {"));
    assert!(text.contains("C(1.0, 2.0, 3.0, 4.0, 5.0, 6.0)"));
    assert!(text.contains("Z()"));
    assert!(text.contains("align: right"));
}

#[test]
fn psm_language_round_trips_streams_continuation_and_break_keep() {
    let json = fixture("psm", "valid-minimal.json");
    let mut document: arrolio::psm::LayoutDocument = serde_json::from_str(&json).unwrap();
    document.streams.push(arrolio::psm::Stream {
        id: "stream-annotation".to_string(),
        flow: arrolio::layoutspec::Flow::Annotation,
        source: None,
        fragments: vec![arrolio::psm::Fragment {
            id: Some("frag-annotation-1-1".to_string()),
            page: 2,
            region: "footnote".to_string(),
            item_range: [0, 2],
            break_kind: arrolio::psm::BreakKind::Column,
            continuation: Some(true),
        }],
    });
    if let BoxItem::TextBlock(block) = &mut document.pages[0].regions[0].items[0] {
        block.style = Some(Style {
            breaks: Some(arrolio::common::Breaks {
                before: Some(arrolio::common::BreakValue::Page),
                after: Some(arrolio::common::BreakValue::Column),
                inside: Some(arrolio::common::BreakValue::Avoid),
            }),
            keep: Some(arrolio::common::Keep {
                with_next: Some(true),
                together: Some(true),
                first: Some(1),
                last: Some(1),
                widows: Some(2),
                orphans: Some(3),
            }),
            ..Default::default()
        });
    } else {
        panic!("fixture has a text block");
    }

    let text = print_psm(&document).expect("prints");
    assert!(text.contains("flow: annotation"));
    assert!(text.contains("break: column"));
    assert!(text.contains("continuation: true"));
    assert!(text.contains("with_next"));
    let parsed = parse_psm(&text).expect("parses");
    assert_eq!(parsed, document);
    assert_eq!(print_psm(&parsed).unwrap(), text);
}

#[test]
fn psm_language_preserves_nested_structure_children_order() {
    let json = fixture("psm", "valid-minimal.json");
    let mut document: arrolio::psm::LayoutDocument = serde_json::from_str(&json).unwrap();
    let root = &mut document.structure;
    root.children
        .push(StructChild::BoxRef(arrolio::psm::BoxRef {
            box_id: "block-2".to_string(),
        }));
    let text = print_psm(&document).unwrap();
    assert!(text.contains("box_ref {"));
    assert_eq!(parse_psm(&text).unwrap(), document);
}

#[test]
fn pps_language_round_trips_fixture() {
    let json = fixture("pps", "valid-minimal.json");
    let page: PagePresentation = serde_json::from_str(&json).expect("fixture deserializes");
    let text = print_pps(&page).expect("prints");
    let parsed = parse_pps(&text).expect("parses");
    assert_eq!(parsed, page);
    assert_eq!(print_pps(&parsed).unwrap(), text);
    assert!(text.starts_with("pps \"0.1.0\" {\n"));
    assert!(text.contains("begin_marked_content {"));
    assert!(text.contains("end_marked_content"));
    assert!(text.contains("glyph_text {"));
    assert!(text.contains("end_annotation {"));
}

#[test]
fn pps_language_covers_every_op() {
    let json = fixture("pps", "valid-minimal.json");
    let mut page: PagePresentation = serde_json::from_str(&json).unwrap();
    let style = Style {
        color: Some("#ff0000".to_string()),
        ..Default::default()
    };
    page.ops = vec![
        page.ops.clone(),
        vec![
            Op::Draw {
                body: DrawBody::Shape(ShapeDraw {
                    shape: ShapeKind::Ellipse,
                    rect: rect(),
                    style: None,
                }),
            },
            Op::Draw {
                body: DrawBody::Path(PathDraw {
                    path: vec![
                        PathCommand {
                            op: PathOp::M,
                            points: Some(vec![[0.0, 0.0]]),
                        },
                        PathCommand {
                            op: PathOp::Z,
                            points: None,
                        },
                    ],
                    style: Some(style),
                }),
            },
            Op::Draw {
                body: DrawBody::Image(ImageDraw {
                    image: "I1".to_string(),
                    rect: rect(),
                }),
            },
            Op::BeginAnnotation {
                kind: AnnotationOpKind::Field,
                id: Some("field-1".to_string()),
                rect: Some(rect()),
                struct_parent: Some(3),
                target: Some(AnnotationTarget::Structured(
                    serde_json::json!({ "name": "amount" })
                        .as_object()
                        .unwrap()
                        .clone(),
                )),
            },
            Op::EndAnnotation { id: None },
            Op::EndAnnotation {
                id: Some("field-1".to_string()),
            },
        ],
    ]
    .into_iter()
    .flatten()
    .collect();

    let text = print_pps(&page).expect("prints");
    let parsed = parse_pps(&text).expect("parses");
    assert_eq!(parsed, page);
    assert_eq!(print_pps(&parsed).unwrap(), text);
    assert!(text.contains("draw_shape {"));
    assert!(text.contains("draw_path {"));
    assert!(text.contains("draw_image {"));
    assert!(text.contains("Z()"));
    assert!(text.contains("name: \"amount\""));
}

#[test]
fn language_reports_typed_errors() {
    let wrong_dialect = parse_psm("pps \"0.1.0\" {\n}\n").unwrap_err();
    assert!(matches!(wrong_dialect, ModelError::Language { .. }));

    let syntax = parse_psm("psm \"0.1.0\" {\n  document: {\n").unwrap_err();
    match syntax {
        ModelError::Language {
            line,
            column,
            message,
        } => {
            assert!(line >= 1);
            assert!(column >= 1);
            assert!(!message.is_empty());
        }
        other => panic!("expected language error, got {other:?}"),
    }

    let unknown_field = parse_pps(
        "pps \"0.1.0\" {\n  page: { number: 1 }\n  ops: []\n  resources: {}\n  bogus: 1\n}\n",
    )
    .unwrap_err();
    assert!(unknown_field.to_string().contains("bogus"));

    let unknown_form = parse_pps(
        "pps \"0.1.0\" {\n  page: { number: 1 }\n  ops: [ mystery { } ]\n  resources: {}\n}\n",
    )
    .unwrap_err();
    assert!(unknown_form.to_string().contains("mystery"));

    let trailing = parse_psm("psm \"0.1.0\" {\n} extra\n").unwrap_err();
    assert!(matches!(trailing, ModelError::Language { .. }));
}

#[test]
fn psm_language_rejects_unknown_constructor() {
    let json = fixture("psm", "valid-minimal.json");
    let text =
        print_psm(&serde_json::from_str::<arrolio::psm::LayoutDocument>(&json).unwrap()).unwrap();
    let broken = text.replacen("rect(72.0, 72.0, 451.28, 697.89)", "blob(72, 72)", 1);
    assert_ne!(broken, text);
    let error = parse_psm(&broken).unwrap_err();
    assert!(error.to_string().contains("blob"));
}
