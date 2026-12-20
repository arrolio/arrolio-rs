use arrolio::common::{PathCommand, PathOp, Point, Rect, Style};
use arrolio::pps::{
    AnnotationOpKind, AnnotationTarget, DrawBody, FontResource, GlyphRun, ImageDraw, ImageFormat,
    ImageResource, Op, PagePresentation, PageRef, PathDraw, Resources, ShapeDraw, ShapeKind,
};
use arrolio::psm::{Orientation, TextDirection};
use arrolio::render_svg::render_svg;
use std::collections::BTreeMap;

fn page(ops: Vec<Op>) -> PagePresentation {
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
    let mut images = BTreeMap::new();
    images.insert(
        "I1".to_string(),
        ImageResource {
            format: ImageFormat::Png,
            image_ref: "assets/fig.png".to_string(),
            width: None,
            height: None,
        },
    );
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
            images: Some(images),
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

#[test]
fn renders_shapes_paths_images_and_text() {
    let style = Style {
        color: Some("#000000".to_string()),
        ..Default::default()
    };
    let presentation = page(vec![
        Op::Draw {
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
        Op::Draw {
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
                        op: PathOp::Z,
                        points: None,
                    },
                ],
                style: None,
            }),
        },
        Op::Draw {
            body: DrawBody::Image(ImageDraw {
                image: "I1".to_string(),
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 50.0,
                },
            }),
        },
        Op::GlyphText {
            run: GlyphRun {
                font: "F1".to_string(),
                glyphs: None,
                text: Some("A < B".to_string()),
                advances: vec![7.0],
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
    ]);
    let svg = render_svg(&presentation, 200.0, 100.0);
    assert!(svg.starts_with("<svg "));
    assert!(svg.contains("viewBox=\"0 0 200 100\""));
    assert!(svg.contains("<rect x=\"10\" y=\"20\" width=\"30\" height=\"5\" fill=\"#000000\"/>"));
    assert!(svg.contains("<path d=\"M 0 0 L 10 0 Z\"/>"));
    assert!(svg.contains("<image href=\"assets/fig.png\""));
    assert!(svg.contains("font-family=\"Times-Roman\""));
    assert!(svg.contains(">A &lt; B</text>"));
    assert!(svg.ends_with("</svg>\n"));
}

#[test]
fn renders_marked_content_groups_and_annotation_links() {
    let presentation = page(vec![
        Op::BeginMarkedContent {
            tag: "P".to_string(),
            mcid: 0,
            struct_id: "struct-p".to_string(),
        },
        Op::EndMarkedContent,
        Op::BeginAnnotation {
            kind: AnnotationOpKind::Link,
            id: Some("ann-1".to_string()),
            rect: None,
            struct_parent: None,
            target: Some(AnnotationTarget::Text("https://example.org".to_string())),
        },
        Op::EndAnnotation {
            id: Some("ann-1".to_string()),
        },
    ]);
    let svg = render_svg(&presentation, 100.0, 100.0);
    assert!(svg.contains("<g data-tag=\"P\" data-mcid=\"0\" data-struct-id=\"struct-p\">"));
    assert!(svg.contains("<a href=\"https://example.org\""));
    assert_eq!(svg.matches("</g>").count(), 1);
}
