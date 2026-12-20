use arrolio::common::{Point, Rect};
use arrolio::pps::{
    AnnotationOpKind, AnnotationTarget, DrawBody, FontResource, GlyphRun, Op, PagePresentation,
    PageRef, Resources, ShapeDraw, ShapeKind,
};
use arrolio::psm::{Orientation, TextDirection};
use arrolio::render_html::render_html;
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
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number: 3,
            page_master: None,
        },
        ops,
        resources: Resources {
            fonts: Some(fonts),
            images: Some(BTreeMap::new()),
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

#[test]
fn renders_fixed_layout_html_page() {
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
                style: None,
            }),
        },
        Op::GlyphText {
            run: GlyphRun {
                font: "F1".to_string(),
                glyphs: None,
                text: Some("A & B".to_string()),
                advances: vec![7.0],
                offsets: None,
                direction: TextDirection::Ltr,
                orientation: Orientation::Upright,
                baseline: Point { x: 12.0, y: 34.0 },
                size: Some(10.0),
                style: None,
                decorations: None,
                id: None,
                anchors: None,
                variation_selectors: None,
            },
        },
    ]);
    let html = render_html(&presentation, 200.0, 100.0);
    assert!(html.starts_with("<div class=\"arrolio-page\" data-page=\"3\""));
    assert!(html.contains("width:200pt;height:100pt"));
    assert!(html.contains("<div style=\"position:absolute;left:10pt;top:20pt;width:30pt;height:5pt;background:transparent;\"></div>"));
    assert!(html.contains("font-family:'Times-Roman';font-size:10pt"));
    assert!(html.contains("A &amp; B"));
    assert!(html.ends_with("</div>\n"));
}

#[test]
fn renders_marked_content_and_links() {
    let presentation = page(vec![
        Op::BeginMarkedContent {
            tag: "P".to_string(),
            mcid: 1,
            struct_id: "struct-p".to_string(),
        },
        Op::EndMarkedContent,
        Op::BeginAnnotation {
            kind: AnnotationOpKind::Link,
            id: Some("a1".to_string()),
            rect: None,
            struct_parent: None,
            target: Some(AnnotationTarget::Text(
                "https://example.org/x?a=1&b=2".to_string(),
            )),
        },
        Op::EndAnnotation { id: None },
    ]);
    let html = render_html(&presentation, 100.0, 100.0);
    assert!(html.contains("data-tag=\"P\" data-mcid=\"1\" data-struct-id=\"struct-p\""));
    assert!(html.contains("<a href=\"https://example.org/x?a=1&amp;b=2\" id=\"a1\">"));
    assert!(html.contains("</a>"));
}
