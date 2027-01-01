use std::collections::BTreeMap;
use std::path::PathBuf;

use arrolio::common::{
    Alignment, CharacterGrid, DecorationKind, Point, Rect, Style as CommonStyle, WritingMode,
};
use arrolio::content_model::{Document, InlineRun, Node, Paragraph, Section};
use arrolio::engine::layout_text;
use arrolio::flowables::{Flowable, LineBreak, PageSequenceStart, TextFlowable, TextStyle};
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::generic_flow_builder::GenericFlowBuilder;
use arrolio::language::{parse_pps, parse_psm, print_pps, print_psm};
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
        furniture: None,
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
        font_fallbacks: Vec::new(),
        font_size: 10.0,
        fill_color: None,
        underline: false,
        overline: false,
        emphasis_dot: false,
        wavy: false,
        side_line: None,
        line_pitch: None,
        line_spacing: 1.2,
        align: Alignment::Left,
        margin_top: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        margin_right: 0.0,
        text_indent: 0.0,
        widows: 1,
        keep_together: false,
        keep_with_next: false,
        page_break_before: false,
        page_break_after: false,
        page: None,
        running: None,
        line_break: LineBreak::Greedy,
        writing_mode: WritingMode::LrTb,
        text_orientation: Default::default(),
        combine_upright: None,
        text_autospace: false,
        font_kerning: false,
        hyphenate: false,
        hyphenation_lang: None,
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
    let document = eikogram_pdf::parse(bytes).expect("rendered PDF parses");
    let object = document.objects.get(&4).expect("content stream object");
    match &object.value {
        eikogram_pdf::Value::Stream { bytes, .. } => String::from_utf8_lossy(bytes).into_owned(),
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
fn underline_draws_in_frame_for_rotated_and_vertical_runs() {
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
                    decorations: None,
                    id: None,
                    anchors: None,
                    variation_selectors: None,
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
                    decorations: None,
                    id: None,
                    anchors: None,
                    variation_selectors: None,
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
                    vertical_metrics: None,
                },
            )])),
            images: None,
            colours: None,
            layers: None,
        },
        character_grid: None,
    };
    let bytes = render_pdf(&page, 100.0, 100.0).expect("renders without crashing");
    let content = content_stream(&bytes);
    // Rotated frame (0, 1, -1, 0): local y = -12 * 0.18 maps to PDF x =
    // 10 + 2.16, local x 0..7 maps to PDF y = 80..87.
    let rotated_x = 10.0 + 12.0 * 0.18;
    assert!(
        content.contains(&format!(
            "{} 80 m {} 87 l\nS\n",
            fmt_number(rotated_x),
            fmt_number(rotated_x)
        )),
        "{content}"
    );
    // Upright Ttb frame (0, -1, 1, 0): local y = -2.16 maps to PDF x =
    // 40 - 2.16, local x 0..7 maps to PDF y = 80..73.
    let vertical_x = 40.0 - 12.0 * 0.18;
    assert!(
        content.contains(&format!(
            "{} 80 m {} 73 l\nS\n",
            fmt_number(vertical_x),
            fmt_number(vertical_x)
        )),
        "{content}"
    );
    assert_eq!(content.matches("\nS\n").count(), 2, "{content}");
}

fn render_single_decoration(run: ParagraphRun) -> (String, GlyphRun) {
    let flowable = TextFlowable::new(vec![run], base_style());
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let pages = lower_psm(&document);
    let glyph = glyph_runs(&pages[0])[0].clone();
    let media = document.pages[0].media_box;
    let bytes = render_pdf(&pages[0], media.width, media.height).expect("renders");
    (content_stream(&bytes), glyph)
}

#[test]
fn style_definition_decorations_parse_round_trip_and_reach_flow_builder_runs() {
    let definition = Definition::from_pairs([
        ("font_name", StyleValue::from("Times-Roman")),
        ("font_size", StyleValue::from(11.0)),
        ("overline", StyleValue::from(true)),
        ("emphasis_dot", StyleValue::from("true")),
        ("wavy", StyleValue::from(true)),
        ("side_line", StyleValue::from("left")),
    ]);
    assert!(definition.overline);
    assert!(definition.emphasis_dot);
    assert!(definition.wavy);
    assert_eq!(definition.side_line.as_deref(), Some("left"));
    let map = definition.to_map();
    assert_eq!(map.get("overline"), Some(&StyleValue::Bool(true)));
    assert_eq!(
        map.get("side_line"),
        Some(&StyleValue::Str("left".to_string()))
    );
    assert_eq!(Definition::from_map(&map), definition);

    let text_style = TextStyle::from(&definition);
    assert!(text_style.overline);
    assert!(text_style.emphasis_dot);
    assert!(text_style.wavy);
    assert_eq!(text_style.side_line.as_deref(), Some("left"));
    let run = text_style.run("name");
    assert!(run.overline);
    assert!(run.emphasis_dot);
    assert!(run.wavy);
    assert_eq!(run.side_line.as_deref(), Some("left"));

    let mut spec = fixture_layout_spec();
    let mut attrs = BTreeMap::new();
    attrs.insert("font_name".to_string(), StyleValue::from("Times-Roman"));
    attrs.insert("font_size".to_string(), StyleValue::from(11.0));
    attrs.insert("overline".to_string(), StyleValue::from(true));
    attrs.insert("emphasis_dot".to_string(), StyleValue::from(true));
    attrs.insert("wavy".to_string(), StyleValue::from(true));
    attrs.insert("side_line".to_string(), StyleValue::from("true"));
    spec.styles.register("decorated", attrs);
    let rules_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors/sample/flow_rules.yml");
    let builder =
        GenericFlowBuilder::from_path(spec, rules_path, None).expect("builder constructs");
    let paragraph = Paragraph::new(vec![InlineRun::new("mapped").with_style_id("decorated")])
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
    let mapped = text
        .runs
        .iter()
        .find(|run| run.text == "mapped")
        .expect("run");
    assert!(mapped.overline);
    assert!(mapped.emphasis_dot);
    assert!(mapped.wavy);
    assert_eq!(mapped.side_line.as_deref(), Some("under"));
}

#[test]
fn character_grid_propagates_to_psm_and_drives_line_pitch() {
    let grid = CharacterGrid {
        char_pitch: 12.0,
        line_pitch: 24.0,
        chars_per_line: 30,
        lines_per_page: 20,
    };
    assert_eq!(grid.line_width(), 360.0);
    assert_eq!(grid.page_height(), 480.0);
    assert!(grid.is_valid());

    let mut page_master = master();
    page_master.character_grid = Some(grid);
    let mut style = base_style();
    style.align = Alignment::Left;
    let run = run_with_font(&"word ".repeat(1500), 10.0);
    let flowable = Flowable::Text(TextFlowable::new(vec![run], style));
    let sequence = Flowable::from(PageSequenceStart::new("main").with_header_template("H %d"));
    let document = arrolio::engine::layout_flowables(
        &page_master,
        "body",
        &[sequence, flowable],
        document_info(),
        None,
    );
    assert!(document.pages.len() >= 2);
    for page in &document.pages {
        assert_eq!(page.character_grid, Some(grid));
        for region in &page.regions {
            for item in &region.items {
                if let BoxItem::TextBlock(block) = item {
                    assert_eq!(
                        block.character_grid,
                        Some(grid),
                        "region {} block {}",
                        region.name,
                        block.id
                    );
                }
            }
        }
    }

    let page = &document.pages[0];
    let body = page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    let BoxItem::TextBlock(block) = &body.items[0] else {
        panic!("expected body text block");
    };
    assert!(block.lines.len() >= 2);
    for pair in block.lines.windows(2) {
        assert!(
            (pair[1].baseline.y - pair[0].baseline.y - 24.0).abs() < 1e-6,
            "baselines {:?} {:?}",
            pair[0].baseline,
            pair[1].baseline
        );
        assert!((pair[0].size.height - 24.0).abs() < 1e-6);
    }
    let header = page
        .regions
        .iter()
        .find(|region| region.name == "before")
        .expect("header region");
    let BoxItem::TextBlock(header_block) = &header.items[0] else {
        panic!("expected header text block");
    };
    assert_eq!(header_block.character_grid, Some(grid));

    let printed = print_psm(&document).expect("prints");
    let parsed = parse_psm(&printed).expect("parses");
    assert_eq!(parsed, document);
}

#[test]
fn all_run_decoration_kinds_flow_through_psm_pps_and_pdf() {
    let mut style = base_style();
    style.font_size = 20.0;
    style.underline = true;
    style.overline = true;
    style.emphasis_dot = true;
    style.wavy = true;
    style.side_line = Some("left".to_string());

    let mut run = run_with_font("ab", 20.0);
    run.underline = true;
    run.overline = true;
    run.emphasis_dot = true;
    run.wavy = true;
    run.side_line = Some("left".to_string());

    let flowable = TextFlowable::new(vec![run], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    let text_run = text_runs(block)[0];
    let decorations = text_run.decorations.as_ref().expect("decorations");
    let kinds: Vec<RunDecorationKind> = decorations.iter().map(|item| item.kind).collect();
    assert_eq!(
        kinds,
        vec![
            RunDecorationKind::Underline,
            RunDecorationKind::Overline,
            RunDecorationKind::SideLine,
            RunDecorationKind::EmphasisDot,
            RunDecorationKind::Wavy,
        ]
    );
    assert_eq!(decorations[0].side, Some(DecorationSide::Under));
    assert_eq!(decorations[1].side, Some(DecorationSide::Over));
    assert_eq!(decorations[2].side, Some(DecorationSide::Left));
    assert_eq!(decorations[3].side, Some(DecorationSide::Under));
    assert_eq!(decorations[4].side, Some(DecorationSide::Under));
    assert_eq!(text_run.style.as_ref().expect("style").decoration, None);
    assert_eq!(block.style.as_ref().expect("style").decoration, None);

    let printed = print_psm(&document).expect("prints");
    let parsed = parse_psm(&printed).expect("parses");
    assert_eq!(parsed, document);

    let pages = lower_psm(&document);
    let glyph = glyph_runs(&pages[0])[0];
    assert_eq!(glyph.decorations.as_ref().map(|items| items.len()), Some(5));
    let pps_printed = print_pps(&pages[0]).expect("pps prints");
    let pps_parsed = parse_pps(&pps_printed).expect("pps parses");
    assert_eq!(pps_parsed, pages[0]);

    let media = document.pages[0].media_box;
    let bytes = render_pdf(&pages[0], media.width, media.height).expect("renders");
    let content = content_stream(&bytes);
    let width: f64 = glyph.advances.iter().sum();
    let underline_y = media.height - (glyph.baseline.y + 20.0 * 0.18);
    let overline_y = media.height - (glyph.baseline.y - 20.0 * 0.80);
    let rule = |y: f64| {
        format!(
            "{} {} m {} {} l\nS\n",
            fmt_number(glyph.baseline.x),
            fmt_number(y),
            fmt_number(glyph.baseline.x + width),
            fmt_number(y)
        )
    };
    // Underline + side-line (left on a horizontal run maps to under).
    assert_eq!(content.matches(&rule(underline_y)).count(), 2, "{content}");
    assert!(content.contains(&rule(overline_y)), "{content}");
    assert_eq!(content.matches("0 0 0 RG").count(), 4, "{content}");
    assert_eq!(content.matches("\nS\n").count(), 4, "{content}");
    // Two glyphs × four cubic Béziers each = 8 emphasis-dot curves.
    assert_eq!(content.matches(" c\n").count(), 8, "{content}");
    // Wavy polyline starts at the baseline rule offset with an `m` then `l`s.
    assert!(
        content.contains(&format!(
            "{} {} m\n",
            fmt_number(glyph.baseline.x),
            fmt_number(underline_y)
        )),
        "{content}"
    );
    assert!(content.matches(" l\n").count() >= 16, "{content}");
}

#[test]
fn each_single_decoration_maps_to_style_decoration_and_draws_in_pdf() {
    let cases: [(DecorationKind, RunDecorationKind, ParagraphRun, &str); 4] = [
        (
            DecorationKind::Overline,
            RunDecorationKind::Overline,
            {
                let mut run = run_with_font("o", 10.0);
                run.overline = true;
                run
            },
            "line",
        ),
        (
            DecorationKind::SideLine,
            RunDecorationKind::SideLine,
            {
                let mut run = run_with_font("s", 10.0);
                run.side_line = Some("under".to_string());
                run
            },
            "line",
        ),
        (
            DecorationKind::EmphasisDot,
            RunDecorationKind::EmphasisDot,
            {
                let mut run = run_with_font("d", 10.0);
                run.emphasis_dot = true;
                run
            },
            "dot",
        ),
        (
            DecorationKind::Wavy,
            RunDecorationKind::Wavy,
            {
                let mut run = run_with_font("w", 10.0);
                run.wavy = true;
                run
            },
            "wavy",
        ),
    ];
    for (kind, run_kind, run, shape) in cases {
        let flowable = TextFlowable::new(vec![run], base_style());
        let document = layout_text(&master(), "body", &[flowable], document_info());
        let block = single_block(&document);
        let text_run = text_runs(block)[0];
        assert_eq!(
            text_run.style.as_ref().expect("style").decoration,
            Some(kind)
        );
        let decorations = text_run.decorations.as_ref().expect("decorations");
        assert_eq!(decorations.len(), 1);
        assert_eq!(decorations[0].kind, run_kind);

        let pages = lower_psm(&document);
        let glyph = glyph_runs(&pages[0])[0];
        assert_eq!(
            glyph.style.as_ref().expect("glyph style").decoration,
            Some(kind)
        );
        assert_eq!(
            glyph.decorations.as_ref().expect("glyph decorations")[0].kind,
            run_kind
        );

        let media = document.pages[0].media_box;
        let bytes = render_pdf(&pages[0], media.width, media.height).expect("renders");
        let content = content_stream(&bytes);
        match shape {
            "line" => assert!(content.contains("l\nS\n"), "{kind:?}: {content}"),
            "dot" => assert!(content.contains(" c\n"), "{kind:?}: {content}"),
            "wavy" => {
                assert!(content.contains(" l\n"), "{kind:?}: {content}");
                assert!(content.contains(" m\n"), "{kind:?}: {content}");
            }
            _ => unreachable!(),
        }
    }
    // Single-declaration side-line with `true` maps to the horizontal under side.
    let mut run = run_with_font("n", 10.0);
    run.side_line = Some("left".to_string());
    let (content, glyph) = render_single_decoration(run);
    assert_eq!(
        glyph.decorations.as_ref().expect("decorations")[0].side,
        Some(DecorationSide::Left)
    );
    assert!(content.contains("l\nS\n"), "{content}");
}

fn line_advances_sum(line: &arrolio::psm::Line) -> f64 {
    line.items
        .iter()
        .filter_map(|item| match item {
            Run::TextRun(run) => run.advances.as_ref(),
            _ => None,
        })
        .flat_map(|advances| advances.iter().copied())
        .sum()
}

fn line_text(line: &arrolio::psm::Line) -> String {
    line.items
        .iter()
        .filter_map(|item| match item {
            Run::TextRun(run) => run.text.as_deref(),
            _ => None,
        })
        .fold(String::new(), |mut text, part| {
            text.push_str(part);
            text
        })
}

fn natural_line_width(line: &arrolio::psm::Line) -> f64 {
    line.items
        .iter()
        .filter_map(|item| match item {
            Run::TextRun(run) => {
                let measurer = GlyphMeasurer::new(&run.font);
                let text = run.text.as_deref().unwrap_or("");
                Some(measurer.width_of_string(text, run.size))
            }
            _ => None,
        })
        .sum()
}

fn body_measure() -> f64 {
    master().geometry("body").body().expect("body region").width
}

const JUSTIFY_TEXT: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega";

#[test]
fn justify_stretches_non_final_lines_to_the_measure() {
    let mut style = base_style();
    style.align = Alignment::Justify;
    let flowable = TextFlowable::new(vec![ParagraphRun::plain(JUSTIFY_TEXT, 10.0)], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    let measure = body_measure();
    assert!(
        block.lines.len() >= 2,
        "expected wrapping: {}",
        block.lines.len()
    );

    let measurer = GlyphMeasurer::new("Times-Roman");
    for line in &block.lines[..block.lines.len() - 1] {
        assert_eq!(line.align, Some(Alignment::Justify));
        let natural = natural_line_width(line);
        assert!(natural < measure - 1e-6);
        let text = line_text(line);
        let spaces = text.chars().filter(|character| *character == ' ').count();
        assert!(spaces > 0);
        let stretch = (measure - natural) / spaces as f64;
        assert!(stretch > 0.0);
        assert!((line_advances_sum(line) - measure).abs() < 1e-6);
        assert!((line.size.width - measure).abs() < 1e-6);
        let Run::TextRun(run) = &line.items[0] else {
            panic!("expected a single text run");
        };
        let advances = run.advances.as_ref().expect("advances");
        for (character, advance) in text.chars().zip(advances.iter()) {
            let expected = if character == ' ' {
                measurer.advance_width(' ', run.size) + stretch
            } else {
                measurer.advance_width(character, run.size)
            };
            assert!(
                (advance - expected).abs() < 1e-6,
                "character {character:?}: advance {advance} != expected {expected}"
            );
        }
    }

    let last = block.lines.last().expect("last line");
    let last_natural = natural_line_width(last);
    let last_sum = line_advances_sum(last);
    assert!((last_sum - last_natural).abs() < 1e-6);
    assert!((last.size.width - last_natural).abs() < 1e-6);
    assert!(last_sum < measure);
}

#[test]
fn justify_positions_multiple_runs_with_stretched_spaces() {
    let mut style = base_style();
    style.align = Alignment::Justify;
    let mut normal = ParagraphRun::plain(
        "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda ",
        10.0,
    );
    normal.font = Some("Times-Roman".to_string());
    let mut bold = ParagraphRun::plain(
        "mu nu xi omicron pi supercalifragilisticexpialidocioussupercalifragilisticexpialidocious",
        10.0,
    );
    bold.font = Some("Times-Bold".to_string());
    let flowable = TextFlowable::new(vec![normal, bold], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    let measure = body_measure();
    let line = &block.lines[0];
    assert_eq!(line.items.len(), 2, "expected two runs on the first line");

    let runs: Vec<&TextRun> = line
        .items
        .iter()
        .map(|item| match item {
            Run::TextRun(run) => run,
            other => panic!("expected text run, got {other:?}"),
        })
        .collect();
    let first_text = runs[0].text.as_deref().expect("first text");
    let second_text = runs[1].text.as_deref().expect("second text");
    assert_eq!(
        first_text,
        "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda "
    );
    assert_eq!(second_text, "mu nu xi omicron pi ");

    let natural = natural_line_width(line);
    let spaces: usize = (first_text.chars().chain(second_text.chars()))
        .filter(|character| *character == ' ')
        .count();
    let stretch = (measure - natural) / spaces as f64;
    assert!(
        stretch > 0.0,
        "natural {natural} measure {measure} spaces {spaces}"
    );
    assert!((line_advances_sum(line) - measure).abs() < 1e-6);
    assert!((line.size.width - measure).abs() < 1e-6);
    assert!(runs[0].offsets.is_none());

    let first_spaces = first_text
        .chars()
        .filter(|character| *character == ' ')
        .count();
    let first_natural = GlyphMeasurer::new("Times-Roman").width_of_string(first_text, 10.0);
    let expected_second_x = first_natural + first_spaces as f64 * stretch;
    let offsets = runs[1].offsets.as_ref().expect("second run offset");
    assert_eq!(offsets.len(), 1);
    assert!((offsets[0].x - expected_second_x).abs() < 1e-6);
    assert_eq!(offsets[0].y, 0.0);

    let pages = lower_psm(&document);
    let glyphs = glyph_runs(&pages[0]);
    assert!(glyphs.len() >= 2);
    let line_baseline_x = line.baseline.x;
    assert!((glyphs[0].baseline.x - line_baseline_x).abs() < 1e-6);
    assert!((glyphs[1].baseline.x - (line_baseline_x + expected_second_x)).abs() < 1e-6);
    let first_line_advances: f64 = glyphs[0]
        .advances
        .iter()
        .chain(glyphs[1].advances.iter())
        .sum();
    assert!((first_line_advances - measure).abs() < 1e-6);
}

#[test]
fn left_right_and_centre_alignment_are_not_justified() {
    let measure = body_measure();
    for align in [Alignment::Left, Alignment::Right, Alignment::Center] {
        let mut style = base_style();
        style.align = align;
        let flowable = TextFlowable::new(vec![ParagraphRun::plain(JUSTIFY_TEXT, 10.0)], style);
        let document = layout_text(&master(), "body", &[flowable], document_info());
        let block = single_block(&document);
        assert!(block.lines.len() >= 2);
        for line in &block.lines {
            let natural = natural_line_width(line);
            assert!((line_advances_sum(line) - natural).abs() < 1e-6);
            assert!((line.size.width - natural).abs() < 1e-6);
            let offset = match align {
                Alignment::Left => 0.0,
                Alignment::Right => measure - natural,
                Alignment::Center => (measure - natural) / 2.0,
                _ => unreachable!(),
            };
            assert!(
                (line.baseline.x - (block.rect.x + offset)).abs() < 1e-6,
                "{align:?}: baseline {} vs {}",
                line.baseline.x,
                block.rect.x + offset
            );
        }
    }
}

#[test]
fn justified_pdf_content_places_glyphs_across_the_measure() {
    let mut style = base_style();
    style.align = Alignment::Justify;
    let flowable = TextFlowable::new(vec![ParagraphRun::plain(JUSTIFY_TEXT, 10.0)], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    let measure = body_measure();
    let pages = lower_psm(&document);
    let glyphs = glyph_runs(&pages[0]);
    let first_line_text = line_text(&block.lines[0]);
    let glyph = glyphs
        .iter()
        .find(|glyph| glyph.text.as_deref() == Some(first_line_text.as_str()))
        .expect("first line glyph run");
    assert!(glyph.advances.len() > 1);
    assert!((glyph.advances.iter().sum::<f64>() - measure).abs() < 1e-6);

    let media = document.pages[0].media_box;
    let bytes = render_pdf(&pages[0], media.width, media.height).expect("renders");
    let content = content_stream(&bytes);
    let chars: Vec<char> = first_line_text.chars().collect();
    let pdf_y = media.height - glyph.baseline.y;
    let mut offset = 0.0;
    let mut last_x = glyph.baseline.x;
    for index in 0..chars.len() {
        if index > 0 {
            offset += glyph.advances[index - 1];
        }
        let tx = glyph.baseline.x + offset;
        assert!(
            content.contains(&format!("{} {} Tm", fmt_number(tx), fmt_number(pdf_y))),
            "missing Tm for glyph {index} at {tx} in:\n{content}"
        );
        last_x = tx;
    }
    let last_advance = glyph.advances.last().copied().unwrap_or(0.0);
    let natural = GlyphMeasurer::new("Times-Roman").width_of_string(&first_line_text, 10.0);
    let natural_last_x = glyph.baseline.x + natural - last_advance;
    assert!(
        last_x > natural_last_x + 1e-3,
        "glyphs did not spread: last {last_x} vs natural {natural_last_x}"
    );
}

#[test]
fn forced_break_line_is_treated_as_paragraph_end() {
    for line_break in [LineBreak::Greedy, LineBreak::KnuthPlass] {
        let mut style = base_style();
        style.align = Alignment::Justify;
        style.line_break = line_break;
        let flowable = TextFlowable::new(
            vec![ParagraphRun::plain("alpha beta gamma\ndelta epsilon", 10.0)],
            style,
        );
        let document = layout_text(&master(), "body", &[flowable], document_info());
        let block = single_block(&document);
        assert_eq!(block.lines.len(), 2, "{line_break:?}");
        assert_eq!(line_text(&block.lines[0]), "alpha beta gamma");
        assert_eq!(line_text(&block.lines[1]), "delta epsilon");
        for line in &block.lines {
            let natural = natural_line_width(line);
            assert!((line_advances_sum(line) - natural).abs() < 1e-6);
            assert!((line.size.width - natural).abs() < 1e-6);
        }
    }
}

#[test]
fn knuth_plass_justifies_non_final_lines() {
    let mut style = base_style();
    style.align = Alignment::Justify;
    style.line_break = LineBreak::KnuthPlass;
    let flowable = TextFlowable::new(vec![ParagraphRun::plain(JUSTIFY_TEXT, 10.0)], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    let measure = body_measure();
    assert!(block.lines.len() >= 2);
    let first = &block.lines[0];
    assert!((line_advances_sum(first) - measure).abs() < 1e-6);
    assert!((first.size.width - measure).abs() < 1e-6);
    let last = block.lines.last().expect("last line");
    assert!((line_advances_sum(last) - natural_line_width(last)).abs() < 1e-6);
}
