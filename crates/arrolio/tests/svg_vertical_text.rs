use std::collections::BTreeMap;

use arrolio::common::Point;
use arrolio::pps::{FontResource, GlyphRun, Op, PagePresentation, PageRef, Resources};
use arrolio::psm::{Orientation, TextDirection};
use arrolio::render_svg::render_svg;

fn fonts() -> BTreeMap<String, FontResource> {
    BTreeMap::from([(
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
    )])
}

fn presentation(ops: Vec<Op>) -> PagePresentation {
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number: 1,
            page_master: Some("body".to_string()),
        },
        ops,
        resources: Resources {
            fonts: Some(fonts()),
            images: None,
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

fn run(text: &str, advances: Vec<f64>, orientation: Orientation, baseline: (f64, f64)) -> GlyphRun {
    GlyphRun {
        font: "F1".to_string(),
        glyphs: None,
        text: Some(text.to_string()),
        advances,
        offsets: None,
        direction: TextDirection::Ttb,
        orientation,
        baseline: Point {
            x: baseline.0,
            y: baseline.1,
        },
        size: Some(20.0),
        style: None,
        decorations: None,
        id: None,
        anchors: None,
        variation_selectors: None,
    }
}

fn attr_list(element: &str, name: &str) -> Option<Vec<f64>> {
    let marker = format!(" {name}=\"");
    let start = element.find(&marker)? + marker.len();
    let end = start + element[start..].find('"')?;
    Some(
        element[start..end]
            .split_whitespace()
            .map(|value| value.parse().expect("numeric list"))
            .collect(),
    )
}

/// One `<text transform="translate(...) rotate(...)">` element, with its
/// glyph-position lists and character content.
struct TransformedText {
    translate: (f64, f64),
    angle: f64,
    xs: Vec<f64>,
    ys: Vec<f64>,
    content: String,
}

impl TransformedText {
    /// Maps every local glyph position through the SVG transform into page
    /// coordinates (canonical top-left, y down).
    fn page_points(&self) -> Vec<(f64, f64)> {
        let (cos, sin) = match self.angle {
            90.0 => (0.0, 1.0),
            -90.0 => (0.0, -1.0),
            _ => {
                let radians = self.angle.to_radians();
                (radians.cos(), radians.sin())
            }
        };
        self.xs
            .iter()
            .zip(&self.ys)
            .map(|(u, v)| {
                (
                    self.translate.0 + u * cos - v * sin,
                    self.translate.1 + u * sin + v * cos,
                )
            })
            .collect()
    }
}

fn transformed_texts(svg: &str) -> Vec<TransformedText> {
    let mut result = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<text ") {
        rest = &rest[start..];
        let open_end = rest.find('>').expect("text open tag");
        let close = rest.find("</text>").expect("text close tag");
        let element = &rest[..close];
        let content = rest[open_end + 1..close].to_string();
        if let Some(transform_start) = element.find("transform=\"") {
            let transform_start = transform_start + "transform=\"".len();
            let transform_end = transform_start + element[transform_start..].find('"').unwrap();
            let transform = &element[transform_start..transform_end];
            let translate_start =
                transform.find("translate(").expect("translate") + "translate(".len();
            let translate_end = translate_start
                + transform[translate_start..]
                    .find(')')
                    .expect("translate end");
            let translate: Vec<f64> = transform[translate_start..translate_end]
                .split_whitespace()
                .map(|value| value.parse().expect("numeric translate"))
                .collect();
            let rotate_start = transform.find("rotate(").expect("rotate") + "rotate(".len();
            let rotate_end =
                rotate_start + transform[rotate_start..].find(')').expect("rotate end");
            let angle: f64 = transform[rotate_start..rotate_end]
                .parse()
                .expect("numeric rotate");
            let count = content.chars().count();
            let mut xs = attr_list(element, "x").unwrap_or_else(|| vec![0.0; count.max(1)]);
            let mut ys = attr_list(element, "y").unwrap_or_else(|| vec![0.0; count.max(1)]);
            if xs.len() == 1 && count > 1 {
                xs = vec![0.0; count];
            }
            if ys.len() == 1 && count > 1 {
                ys = vec![0.0; count];
            }
            result.push(TransformedText {
                translate: (translate[0], translate[1]),
                angle,
                xs,
                ys,
                content,
            });
        }
        rest = &rest[close + "</text>".len()..];
    }
    result
}

#[test]
fn ttb_upright_han_run_rotates_and_advances_down_the_column() {
    let svg = render_svg(
        &presentation(vec![Op::GlyphText {
            run: run("漢字", vec![20.0, 20.0], Orientation::Upright, (80.0, 20.0)),
        }]),
        200.0,
        300.0,
    );
    assert!(
        svg.contains(
            "<text transform=\"translate(80 20) rotate(90)\" x=\"0 20\" font-family=\"Times-Roman\" font-size=\"20\">漢字</text>"
        ),
        "{svg}"
    );
    let texts = transformed_texts(&svg);
    assert_eq!(texts.len(), 1, "{svg}");
    assert_eq!(texts[0].translate, (80.0, 20.0));
    assert_eq!(texts[0].angle, 90.0);
    assert_eq!(texts[0].xs, vec![0.0, 20.0]);
    assert!(texts[0].ys.iter().all(|y| *y == 0.0));
    assert_eq!(texts[0].content, "漢字");
    let points = texts[0].page_points();
    // Upright `ttb` columns advance downward in SVG (+y) by each glyph's
    // advance.
    assert_eq!(points, vec![(80.0, 20.0), (80.0, 40.0)], "{svg}");
    assert!(points[1].1 > points[0].1, "{points:?}");
}

#[test]
fn rotated_latin_run_rotates_minus_90_and_advances_up_from_its_anchor() {
    let svg = render_svg(
        &presentation(vec![Op::GlyphText {
            run: run(
                "abc",
                vec![5.0, 5.0, 5.0],
                Orientation::Rotated,
                (100.0, 80.0),
            ),
        }]),
        200.0,
        300.0,
    );
    assert!(
        svg.contains(
            "<text transform=\"translate(100 80) rotate(-90)\" x=\"0 5 10\" font-family=\"Times-Roman\" font-size=\"20\">abc</text>"
        ),
        "{svg}"
    );
    let texts = transformed_texts(&svg);
    assert_eq!(texts.len(), 1, "{svg}");
    assert_eq!(texts[0].angle, -90.0);
    let points = texts[0].page_points();
    // Rotated runs are anchored at the bottom of their column span and
    // advance upward in SVG (-y) by the glyph's horizontal advance.
    assert_eq!(
        points,
        vec![(100.0, 80.0), (100.0, 75.0), (100.0, 70.0)],
        "{svg}"
    );
    assert!(points[1].1 < points[0].1, "{points:?}");
}

#[test]
fn ttb_run_applies_per_glyph_and_uniform_offsets() {
    let mut offset_run = run(
        "漢。字",
        vec![10.0, 10.0, 10.0],
        Orientation::Upright,
        (100.0, 50.0),
    );
    offset_run.size = Some(10.0);
    offset_run.offsets = Some(vec![
        Point { x: 0.0, y: 0.0 },
        Point { x: 5.0, y: -1.0 },
        Point { x: 0.0, y: 0.0 },
    ]);
    let uniform = GlyphRun {
        font: "F1".to_string(),
        glyphs: None,
        text: Some("字".to_string()),
        advances: vec![20.0],
        offsets: Some(vec![Point { x: 3.0, y: 4.0 }]),
        direction: TextDirection::Ttb,
        orientation: Orientation::Upright,
        baseline: Point { x: 50.0, y: 30.0 },
        size: Some(20.0),
        style: None,
        decorations: None,
        id: None,
        anchors: None,
        variation_selectors: None,
    };
    let svg = render_svg(
        &presentation(vec![
            Op::GlyphText { run: offset_run },
            Op::GlyphText { run: uniform },
        ]),
        200.0,
        300.0,
    );
    // The middle glyph's canonical offset (x 5, y -1) is local (x -1, y -5)
    // in the rotate(90) text frame, giving page point (105, 59).
    assert!(
        svg.contains(
            "<text transform=\"translate(100 50) rotate(90)\" x=\"0 9 20\" y=\"0 -5 0\" font-family=\"Times-Roman\" font-size=\"10\">漢。字</text>"
        ),
        "{svg}"
    );
    // A single uniform offset is applied to the baseline translation.
    assert!(
        svg.contains(
            "<text transform=\"translate(53 34) rotate(90)\" font-family=\"Times-Roman\" font-size=\"20\">字</text>"
        ),
        "{svg}"
    );
    let texts = transformed_texts(&svg);
    assert_eq!(texts.len(), 2, "{svg}");
    assert_eq!(
        texts[0].page_points(),
        vec![(100.0, 50.0), (105.0, 59.0), (100.0, 70.0)],
        "{svg}"
    );
    assert_eq!(texts[1].page_points(), vec![(53.0, 34.0)], "{svg}");
}

#[test]
fn rotated_run_applies_per_glyph_offsets() {
    let mut rotated = run("ab", vec![6.0, 6.0], Orientation::Rotated, (100.0, 80.0));
    rotated.size = Some(10.0);
    rotated.offsets = Some(vec![Point { x: 0.0, y: 0.0 }, Point { x: 2.0, y: -2.0 }]);
    let svg = render_svg(
        &presentation(vec![Op::GlyphText { run: rotated }]),
        200.0,
        300.0,
    );
    // Rotated frame: local +x advances up (-y); the second glyph's canonical
    // offset (2, -2) is local (2, 2) under rotate(-90), giving page point
    // (102, 72).
    assert!(
        svg.contains(
            "<text transform=\"translate(100 80) rotate(-90)\" x=\"0 8\" y=\"0 2\" font-family=\"Times-Roman\" font-size=\"10\">ab</text>"
        ),
        "{svg}"
    );
    let texts = transformed_texts(&svg);
    assert_eq!(texts.len(), 1, "{svg}");
    assert_eq!(
        texts[0].page_points(),
        vec![(100.0, 80.0), (102.0, 72.0)],
        "{svg}"
    );
}

#[test]
fn single_glyph_and_unpositioned_ttb_runs_use_the_transformed_baseline() {
    let single = run("字", vec![10.0], Orientation::Upright, (40.0, 60.0));
    let unpositioned = run("漢字", vec![10.0], Orientation::Upright, (60.0, 10.0));
    let svg = render_svg(
        &presentation(vec![
            Op::GlyphText { run: single },
            Op::GlyphText { run: unpositioned },
        ]),
        200.0,
        300.0,
    );
    assert!(
        svg.contains(
            "<text transform=\"translate(40 60) rotate(90)\" font-family=\"Times-Roman\" font-size=\"20\">字</text>"
        ),
        "{svg}"
    );
    // Advances that do not match the glyph count fall back to one element at
    // the baseline, still rotated.
    assert!(
        svg.contains(
            "<text transform=\"translate(60 10) rotate(90)\" font-family=\"Times-Roman\" font-size=\"20\">漢字</text>"
        ),
        "{svg}"
    );
}

#[test]
fn horizontal_runs_keep_untransformed_text_geometry() {
    let plain = GlyphRun {
        font: "F1".to_string(),
        glyphs: None,
        text: Some("AB".to_string()),
        advances: vec![7.0, 7.0],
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
    };
    let offset = GlyphRun {
        font: "F1".to_string(),
        glyphs: None,
        text: Some("AB".to_string()),
        advances: vec![10.0, 10.0],
        offsets: Some(vec![Point { x: 0.0, y: 0.0 }, Point { x: 2.0, y: 3.0 }]),
        direction: TextDirection::Ltr,
        orientation: Orientation::Upright,
        baseline: Point { x: 10.0, y: 20.0 },
        size: Some(10.0),
        style: None,
        decorations: None,
        id: None,
        anchors: None,
        variation_selectors: None,
    };
    let svg = render_svg(
        &presentation(vec![
            Op::GlyphText { run: plain },
            Op::GlyphText { run: offset },
        ]),
        200.0,
        300.0,
    );
    assert!(
        svg.contains(
            "  <text x=\"12\" y=\"34\" font-family=\"Times-Roman\" font-size=\"11\">AB</text>\n"
        ),
        "{svg}"
    );
    assert!(svg.contains("<text x=\"10\" y=\"20\""), "{svg}");
    assert!(svg.contains("<text x=\"22\" y=\"23\""), "{svg}");
    assert!(!svg.contains("transform="), "{svg}");
    assert!(transformed_texts(&svg).is_empty(), "{svg}");
}

#[test]
fn vertical_svg_rendering_is_deterministic() {
    let mut offset = run(
        "漢。字",
        vec![10.0, 10.0, 10.0],
        Orientation::Upright,
        (100.0, 50.0),
    );
    offset.offsets = Some(vec![
        Point { x: 0.0, y: 0.0 },
        Point { x: 5.0, y: -1.0 },
        Point { x: 0.0, y: 0.0 },
    ]);
    let page = presentation(vec![
        Op::GlyphText {
            run: run("漢字", vec![20.0, 20.0], Orientation::Upright, (80.0, 20.0)),
        },
        Op::GlyphText {
            run: run(
                "abc",
                vec![5.0, 5.0, 5.0],
                Orientation::Rotated,
                (100.0, 80.0),
            ),
        },
        Op::GlyphText { run: offset },
    ]);
    let first = render_svg(&page, 200.0, 300.0);
    let second = render_svg(&page, 200.0, 300.0);
    assert_eq!(first, second);
    let texts = transformed_texts(&first);
    assert_eq!(texts.len(), 3, "{first}");
    assert_eq!(texts.iter().filter(|text| text.angle == 90.0).count(), 2);
    assert_eq!(texts.iter().filter(|text| text.angle == -90.0).count(), 1);
}
