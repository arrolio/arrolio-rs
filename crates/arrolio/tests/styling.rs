use std::collections::BTreeMap;
use std::path::PathBuf;

use arrolio::common::{Alignment, DecorationKind, Point, Rect, Style as CommonStyle};
use arrolio::content_model::{Document, InlineRun, Node, Paragraph, Section};
use arrolio::engine::layout_text;
use arrolio::flowables::{Flowable, LineBreak, TextFlowable, TextStyle};
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::generic_flow_builder::GenericFlowBuilder;
use arrolio::language::{parse_psm, print_psm};
use arrolio::layout_spec::LayoutSpec;
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::{
    lower_psm, AnnotationOpKind, AnnotationTarget, GlyphRun, Op, PagePresentation, PageRef,
    Resources,
};
use arrolio::psm::{
    BoxItem, DecorationSide, DocumentInfo, Orientation, Run, RunDecorationKind, TextDirection,
    TextRun,
};
use arrolio::render_pdf::render_pdf;
use arrolio::style::{Definition, StyleValue};
use arrolio::textlayout::{BaselineShift, ParagraphRun};

fn master() -> PageMaster {
    PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Single(arrolio::common::Length::Integer(72)),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: None,
    }
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Styling".to_string(),
        lang: "en".to_string(),
        direction: arrolio::common::Direction::Ltr,
    }
}

fn base_style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        fill_color: None,
        underline: false,
        line_spacing: 1.2,
        align: Alignment::Left,
        margin_top: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        widows: 1,
        keep_together: false,
        keep_with_next: false,
        page_break_before: false,
        page_break_after: false,
        line_break: LineBreak::Greedy,
    }
}

fn run_with_font(text: &str, font_size: f64) -> ParagraphRun {
    let mut run = ParagraphRun::plain(text, font_size);
    run.font = Some("Times-Roman".to_string());
    run
}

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

fn content_stream(bytes: &[u8]) -> String {
    let document = claricle_pdf::parse(bytes).expect("rendered PDF parses");
    let object = document.objects.get(&4).expect("content stream object");
    match &object.value {
        claricle_pdf::Value::Stream { bytes, .. } => String::from_utf8_lossy(bytes).into_owned(),
        other => panic!("content object is not a stream: {other:?}"),
    }
}

fn single_block(document: &arrolio::psm::LayoutDocument) -> &arrolio::psm::TextBlock {
    let page = &document.pages[0];
    let body = page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    let item = body.items.first().expect("body item");
    let BoxItem::TextBlock(block) = item else {
        panic!("expected text block, got {item:?}");
    };
    block
}

fn text_runs(block: &arrolio::psm::TextBlock) -> Vec<&TextRun> {
    block.lines[0]
        .items
        .iter()
        .map(|item| {
            let Run::TextRun(run) = item else {
                panic!("expected text run, got {item:?}");
            };
            run
        })
        .collect()
}

fn glyph_runs(presentation: &PagePresentation) -> Vec<&GlyphRun> {
    presentation
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::GlyphText { run } => Some(run),
            _ => None,
        })
        .collect()
}

fn fixture_layout_spec() -> LayoutSpec {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors/sample/layout_spec.yml");
    arrolio::layout_spec::Loader::load(path.to_str().expect("utf-8 path"))
        .expect("layout spec loads")
}

#[test]
fn text_style_and_paragraph_run_map_definition_underline_and_colour() {
    let definition = Definition::from_pairs([
        ("font_name", StyleValue::from("Times-Roman")),
        ("font_size", StyleValue::from(12.0)),
        ("fill_color", StyleValue::from("#c00000")),
        ("underline", StyleValue::from(true)),
    ]);
    let style = TextStyle::from(&definition);
    assert_eq!(style.font_name, "Times-Roman");
    assert_eq!(style.font_size, 12.0);
    assert_eq!(style.fill_color.as_deref(), Some("#c00000"));
    assert!(style.underline);

    let mut non_string = definition.clone();
    non_string.fill_color = Some(StyleValue::Int(3));
    assert_eq!(TextStyle::from(&non_string).fill_color, None);

    let mut spec = fixture_layout_spec();
    let mut attrs = BTreeMap::new();
    attrs.insert("font_name".to_string(), StyleValue::from("Times-Roman"));
    attrs.insert("font_size".to_string(), StyleValue::from(11.0));
    attrs.insert("fill_color".to_string(), StyleValue::from("#112233"));
    attrs.insert("underline".to_string(), StyleValue::from(true));
    attrs.insert("character_spacing".to_string(), StyleValue::from(1.5));
    attrs.insert("word_spacing".to_string(), StyleValue::from(3.0));
    spec.styles.register("styled", attrs);

    let rules_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors/sample/flow_rules.yml");
    let builder =
        GenericFlowBuilder::from_path(spec, rules_path, None).expect("builder constructs");
    let paragraph = Paragraph::new(vec![InlineRun::new("mapped").with_style_id("styled")])
        .with_style_id("body");
    let section = Section::new()
        .with_level(1)
        .with_children(vec![Node::Paragraph(paragraph)])
        .with_style_id("section_body_1")
        .with_title_style_id("heading_1");
    let document = Document::new(BTreeMap::new(), vec![section]);
    let flowables = builder.build(&document);
    let text = flowables
        .iter()
        .find_map(|flowable| match flowable {
            Flowable::Text(text) if text.runs.iter().any(|run| run.text == "mapped") => Some(text),
            _ => None,
        })
        .expect("paragraph flowable");
    let run = text
        .runs
        .iter()
        .find(|run| run.text == "mapped")
        .expect("run");
    assert_eq!(run.fill_color.as_deref(), Some("#112233"));
    assert!(run.underline);
    assert_eq!(run.character_spacing, 1.5);
    assert_eq!(run.word_spacing, 3.0);
    assert!(text.style.fill_color.is_none());
    assert!(!text.style.underline);
}

#[test]
fn psm_emits_run_style_underline_decoration_block_style_and_spaced_advances() {
    let mut style = base_style();
    style.align = Alignment::Justify;
    style.fill_color = Some("#c00000".to_string());
    style.underline = true;

    let mut run = ParagraphRun::plain("a b", 10.0);
    run.font = Some("Times-Roman".to_string());
    run.character_spacing = 2.0;
    run.word_spacing = 4.0;
    run.fill_color = Some("#0000ff".to_string());
    run.underline = true;
    run.href = Some("https://example.org/x".to_string());

    let flowable = TextFlowable::new(vec![run], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);

    let block_style = block.style.as_ref().expect("block style");
    assert_eq!(block_style.font.as_deref(), Some("Times-Roman"));
    assert_eq!(block_style.size, Some(arrolio::common::Length::Float(10.0)));
    assert_eq!(block_style.align, Some(Alignment::Justify));
    assert_eq!(block_style.color.as_deref(), Some("#c00000"));
    assert_eq!(block_style.decoration, Some(DecorationKind::Underline));

    let runs = text_runs(block);
    assert_eq!(runs.len(), 1);
    let text_run = runs[0];
    let run_style = text_run.style.as_ref().expect("run style");
    assert_eq!(run_style.font.as_deref(), Some("Times-Roman"));
    assert_eq!(run_style.size, Some(arrolio::common::Length::Float(10.0)));
    assert_eq!(run_style.align, Some(Alignment::Justify));
    assert_eq!(run_style.color.as_deref(), Some("#0000ff"));
    assert_eq!(run_style.decoration, Some(DecorationKind::Underline));
    assert_eq!(
        run_style.extra.get("href").and_then(|value| value.as_str()),
        Some("https://example.org/x")
    );
    let decorations = text_run.decorations.as_ref().expect("decorations");
    assert_eq!(decorations.len(), 1);
    assert_eq!(decorations[0].kind, RunDecorationKind::Underline);
    assert_eq!(decorations[0].side, Some(DecorationSide::Under));
    assert!(text_run.offsets.is_none());

    let measurer = GlyphMeasurer::new("Times-Roman");
    let advances = text_run.advances.as_ref().expect("advances");
    assert_eq!(advances.len(), 3);
    assert!((advances[0] - (measurer.advance_width('a', 10.0) + 2.0)).abs() < 1e-9);
    assert!(
        (advances[1] - (measurer.advance_width(' ', 10.0) + 2.0 + 4.0)).abs() < 1e-9,
        "{advances:?}"
    );
    assert!((advances[2] - measurer.advance_width('b', 10.0)).abs() < 1e-9);

    let printed = print_psm(&document).expect("prints");
    let parsed = parse_psm(&printed).expect("parses");
    assert_eq!(parsed, document);
}

#[test]
fn sub_and_sup_runs_shift_the_baseline_in_psm_pps_and_pdf() {
    let base = run_with_font("A", 10.0);
    let mut sub = run_with_font("2", 10.0);
    sub.font_size_scale = 0.7;
    sub.baseline_shift = Some(BaselineShift::Sub);
    let mut sup = run_with_font("3", 10.0);
    sup.font_size_scale = 0.7;
    sup.baseline_shift = Some(BaselineShift::Sup);

    let flowable = TextFlowable::new(vec![base, sub, sup], base_style());
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    let line_baseline = block.lines[0].baseline;
    let runs = text_runs(block);
    assert_eq!(runs.len(), 3);

    let measurer = GlyphMeasurer::new("Times-Roman");
    let width_a = measurer.width_of_string("A", 10.0);
    let width_2 = measurer.width_of_string("2", 7.0);

    assert!(runs[0].offsets.is_none());
    let offsets_sub = runs[1].offsets.as_ref().expect("sub offsets");
    assert_eq!(offsets_sub.len(), 1);
    assert!((offsets_sub[0].x - width_a).abs() < 1e-9);
    assert!((offsets_sub[0].y - 2.0).abs() < 1e-9);
    let offsets_sup = runs[2].offsets.as_ref().expect("sup offsets");
    assert_eq!(offsets_sup.len(), 1);
    assert!((offsets_sup[0].x - (width_a + width_2)).abs() < 1e-9);
    assert!((offsets_sup[0].y + 4.0).abs() < 1e-9);
    assert_eq!(runs[1].size, 7.0);
    assert_eq!(runs[2].size, 7.0);

    let pages = lower_psm(&document);
    let glyphs = glyph_runs(&pages[0]);
    assert_eq!(glyphs.len(), 3);
    assert_eq!(glyphs[0].baseline, line_baseline);
    assert!((glyphs[1].baseline.x - (line_baseline.x + width_a)).abs() < 1e-9);
    assert!((glyphs[1].baseline.y - (line_baseline.y + 2.0)).abs() < 1e-9);
    assert_eq!(glyphs[1].size, Some(7.0));
    assert!(glyphs[1].offsets.is_none());
    assert!((glyphs[2].baseline.x - (line_baseline.x + width_a + width_2)).abs() < 1e-9);
    assert!((glyphs[2].baseline.y - (line_baseline.y - 4.0)).abs() < 1e-9);
    assert!(glyphs[2].offsets.is_none());

    let media = document.pages[0].media_box;
    let bytes = render_pdf(&pages[0], media.width, media.height).expect("renders");
    let content = content_stream(&bytes);
    for glyph in &glyphs {
        let pdf_y = media.height - glyph.baseline.y;
        assert!(
            content.contains(&format!(
                "{} {} Tm",
                fmt_number(glyph.baseline.x),
                fmt_number(pdf_y)
            )),
            "missing baseline for {:?} in:\n{content}",
            glyph.text
        );
    }
    // Single-character runs take the whole-run Tj path.
    assert!(content.contains("(A) Tj"), "{content}");
    assert!(content.contains("(2) Tj"), "{content}");
    assert!(content.contains("(3) Tj"), "{content}");
}

#[test]
fn pdf_draws_underline_uses_run_colour_and_emits_link_annotation() {
    let mut style = base_style();
    style.font_size = 20.0;
    style.fill_color = Some("#ff0000".to_string());
    style.underline = true;

    let mut first = run_with_font("Go ", 20.0);
    first.fill_color = Some("#00ff00".to_string());
    let mut link = run_with_font("link", 20.0);
    link.underline = true;
    link.fill_color = Some("#0000ff".to_string());
    link.href = Some("https://example.org/link".to_string());

    let flowable = TextFlowable::new(vec![first, link], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    let line_baseline = block.lines[0].baseline;
    let runs = text_runs(block);
    assert_eq!(runs.len(), 2);
    let run_x = GlyphMeasurer::new("Times-Roman").width_of_string("Go ", 20.0);
    let offsets = runs[1].offsets.as_ref().expect("run offset");
    assert_eq!(offsets.len(), 1);
    assert!((offsets[0].x - run_x).abs() < 1e-9);
    assert_eq!(offsets[0].y, 0.0);

    let pages = lower_psm(&document);
    let glyphs = glyph_runs(&pages[0]);
    assert_eq!(glyphs.len(), 2);
    let link_glyph = glyphs[1];
    assert!((link_glyph.baseline.x - (line_baseline.x + run_x)).abs() < 1e-9);
    assert!(link_glyph.offsets.is_none());
    assert_eq!(link_glyph.size, Some(20.0));

    let annotation_index = pages[0]
        .ops
        .iter()
        .position(|op| matches!(op, Op::BeginAnnotation { .. }))
        .expect("begin annotation op");
    match &pages[0].ops[annotation_index] {
        Op::BeginAnnotation {
            kind, rect, target, ..
        } => {
            assert_eq!(*kind, AnnotationOpKind::Link);
            assert_eq!(
                *rect,
                Some(Rect {
                    x: link_glyph.baseline.x,
                    y: link_glyph.baseline.y - 20.0,
                    width: 4.0 * 20.0 * 0.5,
                    height: 22.0,
                })
            );
            assert_eq!(
                *target,
                Some(AnnotationTarget::Text(
                    "https://example.org/link".to_string()
                ))
            );
        }
        other => panic!("expected begin annotation, got {other:?}"),
    }
    assert!(matches!(
        pages[0].ops.get(annotation_index + 1),
        Some(Op::GlyphText { .. })
    ));
    assert!(matches!(
        pages[0].ops.get(annotation_index + 2),
        Some(Op::EndAnnotation { .. })
    ));

    let media = document.pages[0].media_box;
    let bytes = render_pdf(&pages[0], media.width, media.height).expect("renders");
    let content = content_stream(&bytes);
    assert!(content.contains("0 1 0 rg"), "{content}");
    assert!(content.contains("0 0 1 rg"), "{content}");
    // Per-glyph Tm path for the multi-character linked run.
    assert!(content.contains("(l) Tj"), "{content}");
    assert!(content.contains("(k) Tj"), "{content}");

    let advances_sum: f64 = link_glyph.advances.iter().sum();
    let weight = (20.0 * 0.05f64).max(0.5);
    let underline_pdf_y = media.height - (link_glyph.baseline.y + 20.0 * 0.18);
    assert!(
        content.contains(&format!(
            "{} {} m {} {} l\nS\n",
            fmt_number(link_glyph.baseline.x),
            fmt_number(underline_pdf_y),
            fmt_number(link_glyph.baseline.x + advances_sum),
            fmt_number(underline_pdf_y)
        )),
        "{content}"
    );
    assert!(
        content.contains(&format!("{} w\n", fmt_number(weight))),
        "{content}"
    );
    assert_eq!(content.matches("\nS\n").count(), 1, "{content}");

    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/Subtype /Link"), "{text}");
    assert!(text.contains("/URI (https://example.org/link)"), "{text}");
}

#[test]
fn underline_is_skipped_for_rotated_and_vertical_runs() {
    let style = CommonStyle {
        decoration: Some(DecorationKind::Underline),
        ..CommonStyle::default()
    };
    let page = PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number: 1,
            page_master: Some("body".to_string()),
        },
        ops: vec![
            Op::GlyphText {
                run: GlyphRun {
                    font: "F1".to_string(),
                    glyphs: None,
                    text: Some("R".to_string()),
                    advances: vec![7.0],
                    offsets: None,
                    direction: TextDirection::Ltr,
                    orientation: Orientation::Rotated,
                    baseline: Point { x: 10.0, y: 20.0 },
                    size: Some(12.0),
                    style: Some(style.clone()),
                },
            },
            Op::GlyphText {
                run: GlyphRun {
                    font: "F1".to_string(),
                    glyphs: None,
                    text: Some("V".to_string()),
                    advances: vec![7.0],
                    offsets: None,
                    direction: TextDirection::Ttb,
                    orientation: Orientation::Upright,
                    baseline: Point { x: 40.0, y: 20.0 },
                    size: Some(12.0),
                    style: Some(style),
                },
            },
        ],
        resources: Resources {
            fonts: Some(BTreeMap::from([(
                "F1".to_string(),
                arrolio::pps::FontResource {
                    name: "Times-Roman".to_string(),
                    program: None,
                    cid: None,
                    widths: None,
                    to_unicode: None,
                    subset: None,
                    embedded: None,
                },
            )])),
            images: None,
            colours: None,
        },
    };
    let bytes = render_pdf(&page, 100.0, 100.0).expect("renders without crashing");
    let content = content_stream(&bytes);
    assert!(!content.contains("\nS\n"), "{content}");
}
