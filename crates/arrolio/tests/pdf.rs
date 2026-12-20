use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use arrolio::common::{PathCommand, PathOp, Point, Rect, Style};
use arrolio::pps::{
    lower_psm, AnnotationOpKind, AnnotationTarget, DrawBody, FontResource, GlyphRun,
    PagePresentation, PageRef, PathDraw, Resources, ShapeDraw, ShapeKind,
};
use arrolio::psm::{LayoutDocument, Orientation, TextDirection};
use arrolio::render_pdf::render_pdf;
use claricle_pdf::Value;

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn fixture(model: &str, name: &str) -> String {
    fs::read_to_string(schemas_dir().join("fixtures").join(model).join(name))
        .unwrap_or_else(|err| panic!("fixture {model}/{name} readable: {err}"))
}

fn empty_page(
    ops: Vec<arrolio::pps::Op>,
    fonts: BTreeMap<String, FontResource>,
) -> PagePresentation {
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number: 1,
            page_master: Some("body".to_string()),
        },
        ops,
        resources: Resources {
            fonts: Some(fonts),
            images: None,
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

fn times_font() -> BTreeMap<String, FontResource> {
    let mut fonts = BTreeMap::new();
    fonts.insert(
        "F1".to_string(),
        FontResource {
            name: "Times-Roman".to_string(),
            program: None,
            cid: None,
            widths: None,
            to_unicode: None,
            subset: None,
            embedded: None,
            vertical_metrics: None,
        },
    );
    fonts
}

fn content_stream(bytes: &[u8]) -> String {
    let document = claricle_pdf::parse(bytes).expect("rendered PDF parses");
    let object = document.objects.get(&4).expect("content stream object");
    match &object.value {
        Value::Stream { bytes, .. } => String::from_utf8_lossy(bytes).into_owned(),
        other => panic!("content object is not a stream: {other:?}"),
    }
}

fn assert_valid_pdf(bytes: &[u8]) {
    assert!(
        bytes.starts_with(b"%PDF-"),
        "PDF header missing: {:?}",
        &bytes[..bytes.len().min(16)]
    );
    let trimmed = String::from_utf8_lossy(bytes);
    assert!(trimmed.trim_end().ends_with("%%EOF"));
    assert!(bytes.len() > 100, "PDF too short: {} bytes", bytes.len());
    assert!(
        trimmed.contains("/Type /Page"),
        "page dictionary missing: {trimmed}"
    );
    assert!(claricle_pdf::parse(bytes).is_ok());
}

#[test]
fn renders_pps_fixture_as_valid_pdf() {
    let json = fixture("pps", "valid-minimal.json");
    let page: PagePresentation = serde_json::from_str(&json).unwrap();
    let bytes = render_pdf(&page, 595.28, 841.89).expect("renders");

    assert_valid_pdf(&bytes);
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/BaseFont /Times-Roman"));
    assert!(text.contains("/URI (https://example.org)"));
    assert!(text.contains("/Subtype /Link"));

    let content = content_stream(&bytes);
    assert!(content.contains("/P << /MCID 0 >> BDC"), "{content}");
    assert!(content.contains("EMC"), "{content}");
    // "He" has advances matching its two characters: each glyph is placed
    // with its own text matrix.
    assert!(content.contains("(H) Tj"), "{content}");
    assert!(content.contains("(e) Tj"), "{content}");
    assert!(content.contains("BT"), "{content}");
    // The rect at y=72, height 0.5 in a 841.89-tall page flips to y=769.39.
    assert!(content.contains("72 769.39 451.28 0.5 re"), "{content}");
}

#[test]
fn blank_page_renders_with_empty_ops() {
    let page = empty_page(Vec::new(), BTreeMap::new());
    let bytes = render_pdf(&page, 612.0, 792.0).expect("renders blank page");
    assert_valid_pdf(&bytes);
    assert!(content_stream(&bytes).is_empty());
    let document = claricle_pdf::parse(&bytes).unwrap();
    let page_object = &document.objects.get(&3).expect("page object").value;
    let Some(Value::Array(media_box)) = page_object.get(b"MediaBox") else {
        panic!("page has no MediaBox");
    };
    let numbers: Vec<f64> = media_box
        .iter()
        .map(|value| match value {
            Value::Integer(value) => *value as f64,
            Value::Real(value) => *value,
            other => panic!("MediaBox entry is not numeric: {other:?}"),
        })
        .collect();
    assert_eq!(numbers, vec![0.0, 0.0, 612.0, 792.0]);
}

#[test]
fn renders_shapes_paths_text_and_marked_content() {
    let style = Style {
        color: Some("#000000".to_string()),
        extra: serde_json::Map::new(),
        ..Default::default()
    };
    let stroke_style = Style {
        extra: {
            let mut extra = serde_json::Map::new();
            extra.insert(
                "stroke_color".to_string(),
                serde_json::Value::String("#ff0000".to_string()),
            );
            extra.insert("stroke_width".to_string(), serde_json::json!(2.0));
            extra
        },
        ..Default::default()
    };
    let page = empty_page(
        vec![
            arrolio::pps::Op::Draw {
                body: DrawBody::Shape(ShapeDraw {
                    shape: ShapeKind::Rect,
                    rect: Rect {
                        x: 10.0,
                        y: 20.0,
                        width: 30.0,
                        height: 5.0,
                    },
                    style: Some(style.clone()),
                }),
            },
            arrolio::pps::Op::Draw {
                body: DrawBody::Shape(ShapeDraw {
                    shape: ShapeKind::Ellipse,
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 20.0,
                        height: 10.0,
                    },
                    style: Some(style.clone()),
                }),
            },
            arrolio::pps::Op::Draw {
                body: DrawBody::Shape(ShapeDraw {
                    shape: ShapeKind::Polygon,
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 10.0,
                        height: 10.0,
                    },
                    style: Some(style.clone()),
                }),
            },
            arrolio::pps::Op::Draw {
                body: DrawBody::Shape(ShapeDraw {
                    shape: ShapeKind::Line,
                    rect: Rect {
                        x: 1.0,
                        y: 2.0,
                        width: 3.0,
                        height: 4.0,
                    },
                    style: Some(stroke_style),
                }),
            },
            arrolio::pps::Op::Draw {
                body: DrawBody::Path(PathDraw {
                    path: vec![
                        PathCommand {
                            op: PathOp::M,
                            points: Some(vec![[0.0, 0.0]]),
                        },
                        PathCommand {
                            op: PathOp::L,
                            points: Some(vec![[10.0, 0.0]]),
                        },
                        PathCommand {
                            op: PathOp::Q,
                            points: Some(vec![[15.0, 5.0], [10.0, 10.0]]),
                        },
                        PathCommand {
                            op: PathOp::Z,
                            points: None,
                        },
                    ],
                    style: Some(style.clone()),
                }),
            },
            arrolio::pps::Op::Draw {
                body: DrawBody::Path(PathDraw {
                    path: vec![
                        PathCommand {
                            op: PathOp::M,
                            points: Some(vec![[1.0, 1.0]]),
                        },
                        PathCommand {
                            op: PathOp::C,
                            points: Some(vec![[2.0, 1.0], [3.0, 2.0], [4.0, 4.0]]),
                        },
                    ],
                    style: None,
                }),
            },
            arrolio::pps::Op::BeginMarkedContent {
                tag: "P".to_string(),
                mcid: 3,
                struct_id: "struct-p".to_string(),
            },
            arrolio::pps::Op::GlyphText {
                run: GlyphRun {
                    font: "F1".to_string(),
                    glyphs: None,
                    text: Some("AB".to_string()),
                    advances: vec![7.0, 6.0],
                    offsets: None,
                    direction: TextDirection::Ltr,
                    orientation: Orientation::Upright,
                    baseline: Point { x: 12.0, y: 34.0 },
                    size: Some(11.0),
                    style: None,
                    decorations: None,
                    id: None,
                    anchors: None,
                    variation_selectors: None,
                },
            },
            arrolio::pps::Op::EndMarkedContent,
            arrolio::pps::Op::BeginAnnotation {
                kind: AnnotationOpKind::Link,
                id: Some("ann-1".to_string()),
                rect: Some(Rect {
                    x: 12.0,
                    y: 34.0,
                    width: 20.0,
                    height: 10.0,
                }),
                struct_parent: None,
                target: Some(AnnotationTarget::Text("https://example.org/a".to_string())),
            },
            arrolio::pps::Op::EndAnnotation {
                id: Some("ann-1".to_string()),
            },
        ],
        times_font(),
    );

    let bytes = render_pdf(&page, 100.0, 100.0).expect("renders");
    assert_valid_pdf(&bytes);
    let content = content_stream(&bytes);

    // Rect bottom-left flips to 100 - (20 + 5) = 75.
    assert!(content.contains("10 75 30 5 re"), "{content}");
    // Ellipse is four cubic Béziers; the polygon closes with h.
    assert!(content.matches(" c\n").count() >= 5, "{content}");
    // Line stroke colour and width from Style extras.
    assert!(content.contains("1 0 0 RG"), "{content}");
    assert!(content.contains("2 w"), "{content}");
    assert!(content.lines().any(|line| line == "S"), "{content}");
    // Text: two glyphs placed by advances, text baseline flipped to 66.
    assert!(content.contains("(A) Tj"), "{content}");
    assert!(content.contains("(B) Tj"), "{content}");
    assert!(content.contains("12 66 Tm"), "{content}");
    assert!(content.contains("1 0 0 1 19 66 Tm"), "{content}");
    // Marked content wrapper and link annotation.
    assert!(content.contains("/P << /MCID 3 >> BDC"), "{content}");
    assert!(content.contains("EMC"), "{content}");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/Subtype /Link"));
    assert!(text.contains("/URI (https://example.org/a)"));
}

#[test]
fn lowers_psm_fixture_and_renders_pdf() {
    let json = fixture("psm", "valid-minimal.json");
    let document: LayoutDocument = serde_json::from_str(&json).unwrap();
    let media_box = document.pages[0].media_box;
    let pages = lower_psm(&document);
    assert_eq!(pages.len(), 1);

    let bytes = render_pdf(&pages[0], media_box.width, media_box.height).expect("renders");
    assert_valid_pdf(&bytes);
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/BaseFont /Times-Roman"));
    let content = content_stream(&bytes);
    assert!(content.contains("(Hello, World!) Tj"), "{content}");
    assert!(content.contains("/P << /MCID 0 >> BDC"), "{content}");
    assert!(content.contains("EMC"), "{content}");
}

#[test]
fn unknown_font_falls_back_to_helvetica_and_bad_size_is_an_error() {
    let mut fonts = BTreeMap::new();
    fonts.insert(
        "F1".to_string(),
        FontResource {
            name: "Some Unknown Face".to_string(),
            program: None,
            cid: None,
            widths: None,
            to_unicode: None,
            subset: None,
            embedded: None,
            vertical_metrics: None,
        },
    );
    let page = empty_page(
        vec![arrolio::pps::Op::GlyphText {
            run: GlyphRun {
                font: "F1".to_string(),
                glyphs: None,
                text: Some("Plain".to_string()),
                advances: Vec::new(),
                offsets: None,
                direction: TextDirection::Ltr,
                orientation: Orientation::Upright,
                baseline: Point { x: 10.0, y: 10.0 },
                size: Some(12.0),
                style: None,
                decorations: None,
                id: None,
                anchors: None,
                variation_selectors: None,
            },
        }],
        fonts,
    );
    let bytes = render_pdf(&page, 100.0, 100.0).expect("renders");
    assert_valid_pdf(&bytes);
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/BaseFont /Helvetica"), "{text}");

    let empty = empty_page(Vec::new(), BTreeMap::new());
    assert!(render_pdf(&empty, 0.0, 100.0).is_err());
    assert!(render_pdf(&empty, f64::NAN, 100.0).is_err());
}
