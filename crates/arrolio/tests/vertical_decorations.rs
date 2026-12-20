use std::collections::BTreeMap;

use arrolio::common::{Length, Point, WritingMode};
use arrolio::engine::layout_flowables;
use arrolio::flowables::{Flowable, TextFlowable, TextStyle};
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::{lower_psm, FontResource, GlyphRun, Op, PagePresentation, PageRef, Resources};
use arrolio::psm::{
    BoxItem, DecorationSide, DocumentInfo, Orientation, Run, RunDecoration, RunDecorationKind,
    TextBlock, TextDirection, TextRun,
};
use arrolio::render_pdf::{render_pdf, render_pdf_with_report};
use arrolio::render_svg::render_svg;
use arrolio::textlayout::ParagraphRun;

fn fmt_number(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let mut text = format!("{value:.6}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" || text.is_empty() {
        "0".to_string()
    } else {
        text
    }
}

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

fn presentation(ops: Vec<Op>, fonts: BTreeMap<String, FontResource>) -> PagePresentation {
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

fn content_stream(bytes: &[u8]) -> String {
    let document = claricle_pdf::parse(bytes).expect("rendered PDF parses");
    let object = document.objects.get(&4).expect("content stream object");
    match &object.value {
        claricle_pdf::Value::Stream { bytes, .. } => String::from_utf8_lossy(bytes).into_owned(),
        other => panic!("content object is not a stream: {other:?}"),
    }
}

fn tm_lines(content: &str) -> Vec<&str> {
    content
        .lines()
        .filter(|line| line.ends_with(" Tm"))
        .collect()
}

fn decoration(kind: RunDecorationKind, side: DecorationSide) -> RunDecoration {
    RunDecoration {
        kind,
        side: Some(side),
        style: None,
    }
}

fn decorated_vertical_run() -> GlyphRun {
    GlyphRun {
        font: "F1".to_string(),
        glyphs: None,
        text: Some("漢字".to_string()),
        advances: vec![20.0, 20.0],
        offsets: None,
        direction: TextDirection::Ttb,
        orientation: Orientation::Upright,
        baseline: Point { x: 80.0, y: 20.0 },
        size: Some(20.0),
        style: None,
        decorations: Some(vec![
            decoration(RunDecorationKind::Underline, DecorationSide::Under),
            decoration(RunDecorationKind::Overline, DecorationSide::Over),
            decoration(RunDecorationKind::SideLine, DecorationSide::Left),
            decoration(RunDecorationKind::EmphasisDot, DecorationSide::Under),
            decoration(RunDecorationKind::Wavy, DecorationSide::Under),
        ]),
        id: None,
        anchors: None,
        variation_selectors: None,
    }
}

#[test]
fn vertical_decorations_draw_geometry_and_emit_no_diagnostics() {
    let page = presentation(
        vec![Op::GlyphText {
            run: decorated_vertical_run(),
        }],
        fonts(),
    );
    let report = render_pdf_with_report(&page, 200.0, 300.0).expect("renders");
    assert!(
        report.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        report.diagnostics
    );
    let content = content_stream(&report.bytes);

    // Upright Ttb frame (0, -1, 1, 0): baseline (80, 20) in a 300pt page is
    // PDF (80, 280); local +x advances down the column (PDF y decreases),
    // local +y maps to PDF x right. Width = 40pt.
    let left_rule = format!(
        "{} {} m {} {} l\nS\n",
        fmt_number(80.0 - 20.0 * 0.18),
        fmt_number(280.0),
        fmt_number(80.0 - 20.0 * 0.18),
        fmt_number(240.0)
    );
    // Underline and left side-line share the left-of-column rule.
    assert_eq!(content.matches(&left_rule).count(), 2, "{content}");
    let right_rule = format!(
        "{} {} m {} {} l\nS\n",
        fmt_number(80.0 + 20.0 * 0.80),
        fmt_number(280.0),
        fmt_number(80.0 + 20.0 * 0.80),
        fmt_number(240.0)
    );
    assert_eq!(content.matches(&right_rule).count(), 1, "{content}");
    assert_eq!(content.matches("\nS\n").count(), 4, "{content}");

    // Emphasis dots: one filled circle per glyph, centred on each glyph's
    // advance along the column and offset to the local -y side (left).
    let radius = (20.0 * 0.06_f64).max(0.5);
    let dot_x = 80.0 - 20.0 * 0.32;
    for centre_y in [280.0 - 10.0, 280.0 - 30.0] {
        assert!(
            content.contains(&format!(
                "{} {} m\n",
                fmt_number(dot_x + radius),
                fmt_number(centre_y)
            )),
            "missing emphasis dot at {centre_y}:\n{content}"
        );
    }
    assert_eq!(content.matches(" c\n").count(), 8, "{content}");
    assert_eq!(content.matches("h\nf\n").count(), 2, "{content}");

    // Wavy rule starts at the local -y offset and travels down the column.
    assert!(
        content.contains(&format!(
            "{} {} m\n",
            fmt_number(80.0 - 20.0 * 0.18),
            fmt_number(280.0)
        )),
        "{content}"
    );
    assert!(content.matches(" l\n").count() >= 16, "{content}");
    assert!(content.contains("0 -1 1 0 "), "{content}");
}

#[test]
fn vertical_side_line_honours_left_right_and_default_sides() {
    let cases = [
        (Some(DecorationSide::Left), 80.0 - 20.0 * 0.18),
        (Some(DecorationSide::Right), 80.0 + 20.0 * 0.80),
        (None, 80.0 - 20.0 * 0.18),
        (Some(DecorationSide::Under), 80.0 - 20.0 * 0.18),
        (Some(DecorationSide::Over), 80.0 + 20.0 * 0.80),
    ];
    for (side, expected_x) in cases {
        let page = presentation(
            vec![Op::GlyphText {
                run: GlyphRun {
                    font: "F1".to_string(),
                    glyphs: None,
                    text: Some("中".to_string()),
                    advances: vec![20.0],
                    offsets: None,
                    direction: TextDirection::Ttb,
                    orientation: Orientation::Upright,
                    baseline: Point { x: 80.0, y: 20.0 },
                    size: Some(20.0),
                    style: None,
                    decorations: Some(vec![RunDecoration {
                        kind: RunDecorationKind::SideLine,
                        side,
                        style: None,
                    }]),
                    id: None,
                    anchors: None,
                    variation_selectors: None,
                },
            }],
            fonts(),
        );
        let report = render_pdf_with_report(&page, 200.0, 300.0).expect("renders");
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let content = content_stream(&report.bytes);
        let rule = format!(
            "{} {} m {} {} l\nS\n",
            fmt_number(expected_x),
            fmt_number(280.0),
            fmt_number(expected_x),
            fmt_number(260.0)
        );
        assert!(
            content.contains(&rule),
            "side {side:?} missing rule {rule}:\n{content}"
        );
    }
}

#[test]
fn per_glyph_offsets_shift_tm_translations_without_diagnostics() {
    let page = presentation(
        vec![Op::GlyphText {
            run: GlyphRun {
                font: "F1".to_string(),
                glyphs: None,
                text: Some("A。B".to_string()),
                advances: vec![10.0, 10.0, 10.0],
                // Canonical top-left coordinates (x right, y down): the
                // middle glyph is a vertical punctuation mark shifted right
                // half an em and up a tenth of an em.
                offsets: Some(vec![
                    Point { x: 0.0, y: 0.0 },
                    Point { x: 5.0, y: -1.0 },
                    Point { x: 0.0, y: 0.0 },
                ]),
                direction: TextDirection::Ttb,
                orientation: Orientation::Upright,
                baseline: Point { x: 100.0, y: 50.0 },
                size: Some(10.0),
                style: None,
                decorations: None,
                id: None,
                anchors: None,
                variation_selectors: None,
            },
        }],
        fonts(),
    );
    let report = render_pdf_with_report(&page, 200.0, 200.0).expect("renders");
    assert!(
        report
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code != "ARO-RENDERER-005"),
        "{:?}",
        report.diagnostics
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let content = content_stream(&report.bytes);
    // Baseline (100, 50) on a 200pt page is PDF (100, 150). Per glyph:
    // advance down the column plus the PSM offset converted to PDF (dx, -dy).
    assert_eq!(
        tm_lines(&content),
        vec![
            "0 -1 1 0 100 150 Tm",
            "0 -1 1 0 105 141 Tm",
            "0 -1 1 0 100 130 Tm",
        ],
        "{content}"
    );
    assert_eq!(content.matches(" Tj\n").count(), 3, "{content}");
}

#[test]
fn single_glyph_run_applies_offset() {
    let page = presentation(
        vec![Op::GlyphText {
            run: GlyphRun {
                font: "F1".to_string(),
                glyphs: None,
                text: Some("A".to_string()),
                advances: vec![7.0],
                offsets: Some(vec![Point { x: 3.0, y: -2.0 }]),
                direction: TextDirection::Ltr,
                orientation: Orientation::Upright,
                baseline: Point { x: 20.0, y: 30.0 },
                size: Some(10.0),
                style: None,
                decorations: None,
                id: None,
                anchors: None,
                variation_selectors: None,
            },
        }],
        fonts(),
    );
    let report = render_pdf_with_report(&page, 100.0, 100.0).expect("renders");
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let content = content_stream(&report.bytes);
    assert!(
        content.contains("1 0 0 1 23 72 Tm\n"),
        "single-glyph offset not applied:\n{content}"
    );
}

#[test]
fn rtl_per_glyph_offsets_follow_visual_glyph_order() {
    let page = presentation(
        vec![Op::GlyphText {
            run: GlyphRun {
                font: "F1".to_string(),
                glyphs: None,
                text: Some("AB".to_string()),
                advances: vec![7.0, 5.0],
                offsets: Some(vec![Point { x: 0.0, y: 0.0 }, Point { x: 3.0, y: 4.0 }]),
                direction: TextDirection::Rtl,
                orientation: Orientation::Upright,
                baseline: Point { x: 10.0, y: 20.0 },
                size: Some(10.0),
                style: None,
                decorations: None,
                id: None,
                anchors: None,
                variation_selectors: None,
            },
        }],
        fonts(),
    );
    let report = render_pdf_with_report(&page, 100.0, 100.0).expect("renders");
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let content = content_stream(&report.bytes);
    // Visual order is B then A; B's offset is (3, 4) and A follows B's
    // 5pt advance. PDF y is 100 - 20 = 80, offsets flip y.
    assert_eq!(
        tm_lines(&content),
        vec!["1 0 0 1 13 76 Tm", "1 0 0 1 15 80 Tm"],
        "{content}"
    );
    let b = content.find("(B) Tj").expect("B drawn");
    let a = content.find("(A) Tj").expect("A drawn");
    assert!(b < a, "{content}");
}

#[test]
fn unmappable_offset_count_still_reports_renderer_005() {
    let page = presentation(
        vec![Op::GlyphText {
            run: GlyphRun {
                font: "F1".to_string(),
                glyphs: None,
                text: Some("ABC".to_string()),
                advances: vec![10.0, 10.0, 10.0],
                offsets: Some(vec![Point { x: 1.0, y: 0.0 }, Point { x: 2.0, y: 0.0 }]),
                direction: TextDirection::Ttb,
                orientation: Orientation::Upright,
                baseline: Point { x: 50.0, y: 20.0 },
                size: Some(10.0),
                style: None,
                decorations: None,
                id: None,
                anchors: None,
                variation_selectors: None,
            },
        }],
        fonts(),
    );
    let report = render_pdf_with_report(&page, 100.0, 100.0).expect("renders");
    assert!(
        report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "ARO-RENDERER-005"),
        "expected ARO-RENDERER-005 in {:?}",
        report.diagnostics
    );
    let content = content_stream(&report.bytes);
    assert_eq!(tm_lines(&content).len(), 3, "{content}");
}

fn master() -> PageMaster {
    PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Single(Length::Integer(72)),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: None,
        furniture: None,
    }
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Vertical decorations".to_string(),
        lang: "zh-Hant".to_string(),
        direction: arrolio::common::Direction::Ltr,
    }
}

fn body_block(document: &arrolio::psm::LayoutDocument) -> &TextBlock {
    let page = &document.pages[0];
    let region = page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    let item = region.items.first().expect("body item");
    match item {
        BoxItem::TextBlock(block) => block,
        other => panic!("expected text block, got {other:?}"),
    }
}

fn text_runs(block: &TextBlock) -> Vec<&TextRun> {
    block
        .lines
        .iter()
        .flat_map(|line| line.items.iter())
        .map(|item| match item {
            Run::TextRun(run) => run,
            other => panic!("expected text run, got {other:?}"),
        })
        .collect()
}

#[test]
fn engine_vertical_decorations_flow_through_psm_pps_and_pdf() {
    let mut style = TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        writing_mode: WritingMode::TbRl,
        ..TextStyle::default()
    };
    style.side_line = Some("left".to_string());
    style.emphasis_dot = true;
    let run = style.run("漢字");
    let flowable = Flowable::Text(TextFlowable::new(vec![run], style));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );

    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 1);
    let decorations = runs[0].decorations.as_ref().expect("decorations");
    let kinds: Vec<(RunDecorationKind, Option<DecorationSide>)> = decorations
        .iter()
        .map(|item| (item.kind, item.side))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (RunDecorationKind::SideLine, Some(DecorationSide::Left)),
            (RunDecorationKind::EmphasisDot, Some(DecorationSide::Under)),
        ]
    );

    let pages = lower_psm(&document);
    let glyph = pages[0]
        .ops
        .iter()
        .find_map(|op| match op {
            Op::GlyphText { run } if run.text.as_deref() == Some("漢字") => Some(run),
            _ => None,
        })
        .expect("vertical glyph run");
    assert_eq!(glyph.direction, TextDirection::Ttb);
    assert_eq!(glyph.orientation, Orientation::Upright);
    assert_eq!(
        glyph
            .decorations
            .as_ref()
            .map(|items| items.len())
            .unwrap_or(0),
        2
    );
    assert!(glyph.offsets.is_none());

    let media = document.pages[0].media_box;
    let report = render_pdf_with_report(&pages[0], media.width, media.height).expect("renders");
    assert!(
        report.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        report.diagnostics
    );
    let content = content_stream(&report.bytes);
    assert!(content.contains("0 -1 1 0 "), "{content}");

    let width: f64 = glyph.advances.iter().sum();
    let size = glyph.size.unwrap_or(10.0);
    let weight = (size * 0.05).max(0.5);
    let rule_x = glyph.baseline.x - size * 0.18;
    let top_y = media.height - glyph.baseline.y;
    let side_line = format!(
        "{} {} m {} {} l\nS\n",
        fmt_number(rule_x),
        fmt_number(top_y),
        fmt_number(rule_x),
        fmt_number(top_y - width)
    );
    assert!(
        content.contains(&format!("{} w\n{side_line}", fmt_number(weight))),
        "vertical side-line rule missing:\n{content}"
    );
    // Two glyphs × four cubic Béziers each for the emphasis dots.
    assert_eq!(content.matches(" c\n").count(), 8, "{content}");
    assert_eq!(content.matches("h\nf\n").count(), 2, "{content}");
}

#[test]
fn vertical_punctuation_offsets_reach_the_pdf_tm() {
    let style = TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        writing_mode: WritingMode::TbRl,
        ..TextStyle::default()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢。字", 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let line_baseline = block.lines[0].baseline;
    let runs = text_runs(block);
    let punctuation = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("。"))
        .expect("punctuation run");
    let offsets = punctuation.offsets.as_ref().expect("punctuation offset");
    assert!((offsets[0].x - 5.0).abs() < 1e-9, "{offsets:?}");
    assert!((offsets[0].y - 9.0).abs() < 1e-9, "{offsets:?}");

    let pages = lower_psm(&document);
    let glyph = pages[0]
        .ops
        .iter()
        .find_map(|op| match op {
            Op::GlyphText { run } if run.text.as_deref() == Some("。") => Some(run),
            _ => None,
        })
        .expect("punctuation glyph run");
    // The uniform PSM offset is folded into the PPS baseline: half an em
    // right of the column and one em down the column (minus the tenth-em
    // upward placement shift).
    assert!(
        (glyph.baseline.x - (line_baseline.x + 5.0)).abs() < 1e-6,
        "{:?} vs {line_baseline:?}",
        glyph.baseline
    );
    assert!(
        (glyph.baseline.y - (line_baseline.y + 9.0)).abs() < 1e-6,
        "{:?} vs {line_baseline:?}",
        glyph.baseline
    );
    assert!(glyph.offsets.is_none());

    let media = document.pages[0].media_box;
    let report = render_pdf_with_report(&pages[0], media.width, media.height).expect("renders");
    assert!(
        report.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        report.diagnostics
    );
    let content = content_stream(&report.bytes);
    let expected = format!(
        "0 -1 1 0 {} {} Tm\n",
        fmt_number(glyph.baseline.x),
        fmt_number(media.height - glyph.baseline.y)
    );
    assert!(
        content.contains(&expected),
        "punctuation Tm {expected} missing:\n{content}"
    );
}

#[test]
fn vertical_decorations_render_deterministically() {
    let page = presentation(
        vec![Op::GlyphText {
            run: decorated_vertical_run(),
        }],
        fonts(),
    );
    let first = render_pdf_with_report(&page, 200.0, 300.0).expect("renders");
    let second = render_pdf_with_report(&page, 200.0, 300.0).expect("renders");
    assert_eq!(first.bytes, second.bytes);
    let plain = render_pdf(&page, 200.0, 300.0).expect("renders");
    assert_eq!(first.bytes, plain);
    assert!(first.diagnostics.is_empty(), "{:?}", first.diagnostics);
    let svg = render_svg(&page, 200.0, 300.0);
    assert_eq!(svg, render_svg(&page, 200.0, 300.0));
}

#[test]
fn svg_renders_vertical_and_horizontal_decorations() {
    let vertical = decorated_vertical_run();
    let horizontal = GlyphRun {
        font: "F1".to_string(),
        glyphs: None,
        text: Some("AB".to_string()),
        advances: vec![10.0, 10.0],
        offsets: None,
        direction: TextDirection::Ltr,
        orientation: Orientation::Upright,
        baseline: Point { x: 20.0, y: 30.0 },
        size: Some(10.0),
        style: None,
        decorations: Some(vec![decoration(
            RunDecorationKind::Underline,
            DecorationSide::Under,
        )]),
        id: None,
        anchors: None,
        variation_selectors: None,
    };
    let page = presentation(
        vec![
            Op::GlyphText { run: vertical },
            Op::GlyphText { run: horizontal },
        ],
        fonts(),
    );
    let svg = render_svg(&page, 200.0, 300.0);
    // Vertical run: local +x advances down the SVG canvas (y down), local
    // +y maps right. The 40pt column starts at y = 20.
    assert!(
        svg.contains(
            "<line x1=\"76.4\" y1=\"20\" x2=\"76.4\" y2=\"60\" stroke=\"#000000\" stroke-width=\"1\"/>"
        ),
        "{svg}"
    );
    assert!(
        svg.contains(
            "<line x1=\"96\" y1=\"20\" x2=\"96\" y2=\"60\" stroke=\"#000000\" stroke-width=\"1\"/>"
        ),
        "{svg}"
    );
    assert!(
        svg.contains("<circle cx=\"73.6\" cy=\"30\" r=\"1.2\" fill=\"#000000\"/>"),
        "{svg}"
    );
    assert!(
        svg.contains("<circle cx=\"73.6\" cy=\"50\" r=\"1.2\" fill=\"#000000\"/>"),
        "{svg}"
    );
    assert!(svg.contains("<polyline points=\"76.4,20 "), "{svg}");
    // Horizontal run underline sits below the baseline.
    assert!(
        svg.contains(
            "<line x1=\"20\" y1=\"31.8\" x2=\"40\" y2=\"31.8\" stroke=\"#000000\" stroke-width=\"0.5\"/>"
        ),
        "{svg}"
    );
}

#[test]
fn svg_applies_uniform_and_per_glyph_offsets() {
    let uniform = GlyphRun {
        font: "F1".to_string(),
        glyphs: None,
        text: Some("A".to_string()),
        advances: vec![7.0],
        offsets: Some(vec![Point { x: 3.0, y: 4.0 }]),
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
    let per_glyph = GlyphRun {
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
    let page = presentation(
        vec![
            Op::GlyphText { run: uniform },
            Op::GlyphText { run: per_glyph },
        ],
        fonts(),
    );
    let svg = render_svg(&page, 200.0, 300.0);
    assert!(svg.contains("<text x=\"13\" y=\"24\""), "{svg}");
    assert!(svg.contains("<text x=\"10\" y=\"20\""), "{svg}");
    assert!(svg.contains(">A</text>"), "{svg}");
    assert!(svg.contains("<text x=\"22\" y=\"23\""), "{svg}");
    assert!(svg.contains(">B</text>"), "{svg}");
}

#[test]
fn horizontal_decoration_geometry_is_unchanged() {
    let run = GlyphRun {
        font: "F1".to_string(),
        glyphs: None,
        text: Some("AB".to_string()),
        advances: vec![10.0, 10.0],
        offsets: None,
        direction: TextDirection::Ltr,
        orientation: Orientation::Upright,
        baseline: Point { x: 20.0, y: 30.0 },
        size: Some(10.0),
        style: None,
        decorations: Some(vec![
            decoration(RunDecorationKind::Underline, DecorationSide::Under),
            decoration(RunDecorationKind::Overline, DecorationSide::Over),
            decoration(RunDecorationKind::EmphasisDot, DecorationSide::Under),
        ]),
        id: None,
        anchors: None,
        variation_selectors: None,
    };
    let page = presentation(vec![Op::GlyphText { run }], fonts());
    let report = render_pdf_with_report(&page, 100.0, 100.0).expect("renders");
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let content = content_stream(&report.bytes);
    let baseline_pdf_y = 100.0 - 30.0;
    let underline = format!(
        "{} {} m {} {} l\nS\n",
        fmt_number(20.0),
        fmt_number(baseline_pdf_y - 10.0 * 0.18),
        fmt_number(40.0),
        fmt_number(baseline_pdf_y - 10.0 * 0.18)
    );
    let overline = format!(
        "{} {} m {} {} l\nS\n",
        fmt_number(20.0),
        fmt_number(baseline_pdf_y + 10.0 * 0.80),
        fmt_number(40.0),
        fmt_number(baseline_pdf_y + 10.0 * 0.80)
    );
    assert!(content.contains(&underline), "{content}");
    assert!(content.contains(&overline), "{content}");
    assert_eq!(content.matches(" c\n").count(), 8, "{content}");
}
