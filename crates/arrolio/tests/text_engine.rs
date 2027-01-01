use std::collections::BTreeMap;

use arrolio::common::{Alignment, Direction, Length, Point, WritingMode};
use arrolio::engine::layout_text;
use arrolio::flowables::{LineBreak, TextFlowable, TextStyle};
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::{lower_psm, FontResource, GlyphRun, Op, PagePresentation, PageRef, Resources};
use arrolio::psm::{BoxItem, DocumentInfo, Orientation, Run, TextBlock, TextDirection};
use arrolio::render_pdf::render_pdf;
use arrolio::text_direction::{base_direction, paragraph_levels, visual_order};
use arrolio::textlayout::knuth_plass::knuth_plass_layout;
use arrolio::textlayout::{
    break_opportunities, greedy_layout, greedy_layout_with_direction, BreakKind, ParagraphRun,
    RunDirection,
};

fn times() -> GlyphMeasurer {
    GlyphMeasurer::new("Times-Roman")
}

/// A measurer with no registered metrics: every character is priced at
/// 0.5em, giving uniform widths for CJK test strings.
fn uniform_measurer() -> GlyphMeasurer {
    GlyphMeasurer::new("Test-CJK")
}

fn soft_offsets(text: &str, measurer: &GlyphMeasurer) -> Vec<usize> {
    let runs = vec![ParagraphRun::plain(text, 10.0)];
    break_opportunities(&runs, measurer)
        .into_iter()
        .filter(|opportunity| opportunity.kind == BreakKind::Soft)
        .map(|opportunity| opportunity.char_offset)
        .collect()
}

#[test]
fn uax14_breaks_after_slashes_hyphens_and_around_em_dashes() {
    let measurer = times();
    assert_eq!(soft_offsets("a/b-c.d", &measurer), vec![2, 4]);
    // UAX #14 class B2 allows a break on both sides of an em dash.
    assert_eq!(soft_offsets("word\u{2014}word", &measurer), vec![4, 5]);
    // Soft hyphen and zero-width space remain opportunities.
    assert_eq!(soft_offsets("ab\u{00ad}cd", &measurer), vec![3]);
    assert_eq!(soft_offsets("ab\u{200b}cd", &measurer), vec![3]);
}

#[test]
fn uax14_forced_newline_is_reported_before_the_newline_and_ends_with_end() {
    let measurer = times();
    let runs = vec![ParagraphRun::plain("aa\nbb", 10.0)];
    let opportunities = break_opportunities(&runs, &measurer);
    assert_eq!(opportunities[0].kind, BreakKind::Start);
    assert_eq!(opportunities.last().map(|o| o.kind), Some(BreakKind::End));
    let forced: Vec<&arrolio::textlayout::BreakOpportunity> = opportunities
        .iter()
        .filter(|opportunity| opportunity.kind == BreakKind::Forced)
        .collect();
    assert_eq!(forced.len(), 1);
    assert_eq!(forced[0].char_offset, 2);
    let lines = greedy_layout(&runs, &measurer, 100.0, Alignment::Left);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].placed_runs[0].run.text, "aa");
    assert_eq!(lines[1].placed_runs[0].run.text, "bb");
}

#[test]
fn cjk_ideographs_break_between_each_other() {
    let measurer = times();
    assert_eq!(
        soft_offsets("\u{4f60}\u{597d}\u{4e16}\u{754c}", &measurer),
        vec![1, 2, 3]
    );

    // At 5pt per glyph a 10pt measure fits two ideographs per line.
    let runs = vec![ParagraphRun::plain(
        "\u{4f60}\u{597d}\u{4e16}\u{754c}",
        10.0,
    )];
    let lines = greedy_layout(&runs, &uniform_measurer(), 10.0, Alignment::Left);
    let texts: Vec<&str> = lines
        .iter()
        .map(|line| line.placed_runs[0].run.text.as_str())
        .collect();
    assert_eq!(texts, vec!["\u{4f60}\u{597d}", "\u{4e16}\u{754c}"]);
}

#[test]
fn kinsoku_keeps_closing_punctuation_off_line_starts_and_opening_off_line_ends() {
    let measurer = times();

    // "ni hao ju hao shi jie": no break before the closing brackets.
    let closing = "\u{4f60}\u{597d}\u{3002}\u{300d}\u{4e16}\u{754c}";
    let offsets = soft_offsets(closing, &measurer);
    assert!(offsets.contains(&1));
    assert!(offsets.contains(&4), "{offsets:?}");
    assert!(!offsets.contains(&2), "break before U+3002: {offsets:?}");
    assert!(!offsets.contains(&3), "break before U+300D: {offsets:?}");

    // No break after the opening corner bracket or before the closing one.
    let opening = "\u{300c}\u{4f60}\u{597d}\u{300d}\u{4e16}\u{754c}";
    let offsets = soft_offsets(opening, &measurer);
    assert!(!offsets.contains(&1), "break after U+300C: {offsets:?}");
    assert!(offsets.contains(&2));
    assert!(!offsets.contains(&3), "break before U+300D: {offsets:?}");
    assert!(offsets.contains(&4));

    // Common Chinese sentence: commas, full stops and question marks stay
    // attached to the preceding ideograph.
    let sentence = "\u{4f60}\u{597d}\u{ff0c}\u{4e16}\u{754c}\u{3002}\u{5417}\u{ff1f}";
    let offsets = soft_offsets(sentence, &measurer);
    assert!(!offsets.contains(&2), "break before U+FF0C: {offsets:?}");
    assert!(!offsets.contains(&5), "break before U+3002: {offsets:?}");
    assert!(!offsets.contains(&7), "break before U+FF1F: {offsets:?}");

    // Greedy layout with a two-glyph measure never starts a line with a
    // closing mark: the unbreakable "hao, ju" group overflows instead.
    let runs = vec![ParagraphRun::plain(closing, 10.0)];
    let lines = greedy_layout(&runs, &uniform_measurer(), 10.0, Alignment::Left);
    let texts: Vec<&str> = lines
        .iter()
        .map(|line| line.placed_runs[0].run.text.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["\u{4f60}", "\u{597d}\u{3002}\u{300d}", "\u{4e16}\u{754c}"]
    );
}

#[test]
fn knuth_plass_breaks_cjk_ideographs() {
    let measurer = uniform_measurer();
    let runs = vec![ParagraphRun::plain(
        "\u{4f60}\u{597d}\u{4e16}\u{754c}",
        10.0,
    )];
    let lines = knuth_plass_layout(&runs, &measurer, 10.0, Alignment::Left);
    assert!(lines.len() >= 2, "{lines:?}");
    let combined: String = lines
        .iter()
        .flat_map(|line| line.placed_runs.iter())
        .map(|placed| placed.run.text.as_str())
        .collect();
    assert_eq!(combined, "\u{4f60}\u{597d}\u{4e16}\u{754c}");
    let first_line: String = lines[0]
        .placed_runs
        .iter()
        .map(|placed| placed.run.text.as_str())
        .collect();
    assert!(!first_line.is_empty());
}

#[test]
fn uax9_base_direction_levels_and_visual_order() {
    assert_eq!(base_direction("hello world", None), Direction::Ltr);
    assert_eq!(base_direction("", None), Direction::Ltr);
    assert_eq!(
        base_direction("\u{5e9}\u{5dc}\u{5d5}\u{5dd}", None),
        Direction::Rtl
    );
    assert_eq!(
        base_direction("\u{645}\u{631}\u{62d}\u{628}\u{627}", None),
        Direction::Rtl
    );
    // Explicit direction overrides the first strong character.
    assert_eq!(
        base_direction("hello", Some(Direction::Rtl)),
        Direction::Rtl
    );
    assert_eq!(
        base_direction("\u{5e9}\u{5dc}\u{5d5}\u{5dd}", Some(Direction::Ltr)),
        Direction::Ltr
    );

    // "abc" embedded in an RTL paragraph is level 2 (even, LTR); Hebrew
    // letters resolve to level 1.
    let levels = paragraph_levels("abc \u{5e9}\u{5dc}\u{5d5}\u{5dd}", Some(Direction::Rtl));
    assert_eq!(levels.len(), 8);
    assert_eq!(&levels[..3], &[2, 2, 2]);
    assert_eq!(levels[4], 1);

    assert_eq!(
        visual_order(
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}",
            None
        ),
        "\u{5dd}\u{5dc}\u{5d5}\u{5e2} \u{5dd}\u{5d5}\u{5dc}\u{5e9}"
    );
    assert_eq!(
        visual_order("abc \u{5e9}\u{5dc}\u{5d5}\u{5dd}", Some(Direction::Rtl)),
        "\u{5dd}\u{5d5}\u{5dc}\u{5e9} abc"
    );
}

#[test]
fn pure_rtl_paragraph_gets_rtl_direction_and_logical_text() {
    let measurer = times();
    let runs = vec![ParagraphRun::plain(
        "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}",
        10.0,
    )];
    let lines = greedy_layout(&runs, &measurer, 1000.0, Alignment::Left);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].placed_runs.len(), 1);
    let placed = &lines[0].placed_runs[0];
    assert_eq!(placed.run.direction, Some(RunDirection::Rtl));
    assert_eq!(
        placed.run.text,
        "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}"
    );
    assert_eq!(placed.x_offset, 0.0);

    let arabic = vec![ParagraphRun::plain(
        "\u{645}\u{631}\u{62d}\u{628}\u{627}",
        10.0,
    )];
    let lines = greedy_layout(&arabic, &measurer, 1000.0, Alignment::Left);
    assert_eq!(
        lines[0].placed_runs[0].run.direction,
        Some(RunDirection::Rtl)
    );
}

#[test]
fn mixed_direction_paragraph_reorders_runs_visually() {
    let measurer = times();
    let runs = vec![ParagraphRun::plain(
        "abc \u{5e9}\u{5dc}\u{5d5}\u{5dd}",
        10.0,
    )];
    let lines = greedy_layout_with_direction(
        &runs,
        &measurer,
        1000.0,
        Alignment::Left,
        Some(RunDirection::Rtl),
    );
    assert_eq!(lines.len(), 1);
    let placed = &lines[0].placed_runs;
    assert_eq!(placed.len(), 2);
    assert_eq!(placed[0].run.text, " \u{5e9}\u{5dc}\u{5d5}\u{5dd}");
    assert_eq!(placed[0].run.direction, Some(RunDirection::Rtl));
    assert_eq!(placed[1].run.text, "abc");
    assert_eq!(placed[1].run.direction, Some(RunDirection::Ltr));
    assert_eq!(placed[0].x_offset, 0.0);
    let first_width = measurer.width_of_run(" \u{5e9}\u{5dc}\u{5d5}\u{5dd}", 10.0, 0.0, 0.0);
    assert!((placed[1].x_offset - first_width).abs() < 1e-9);
    // The logical text is preserved across the reordered runs.
    let logical: String = placed.iter().map(|p| p.run.text.as_str()).collect();
    assert_eq!(logical, " \u{5e9}\u{5dc}\u{5d5}\u{5dd}abc");

    // An auto-detected LTR paragraph keeps Latin first and marks Hebrew RTL.
    let lines = greedy_layout(&runs, &measurer, 1000.0, Alignment::Left);
    let placed = &lines[0].placed_runs;
    assert_eq!(placed.len(), 2);
    assert_eq!(placed[0].run.text, "abc ");
    assert_eq!(placed[0].run.direction, Some(RunDirection::Ltr));
    assert_eq!(placed[1].run.text, "\u{5e9}\u{5dc}\u{5d5}\u{5dd}");
    assert_eq!(placed[1].run.direction, Some(RunDirection::Rtl));

    // A run-level explicit direction supplies the paragraph base direction.
    let mut rtl_run = ParagraphRun::plain("abc \u{5e9}\u{5dc}\u{5d5}\u{5dd}", 10.0);
    rtl_run.direction = Some(RunDirection::Rtl);
    let lines = greedy_layout(&[rtl_run], &measurer, 1000.0, Alignment::Left);
    assert_eq!(
        lines[0].placed_runs[0].run.text,
        " \u{5e9}\u{5dc}\u{5d5}\u{5dd}"
    );
    assert_eq!(
        lines[0].placed_runs[0].run.direction,
        Some(RunDirection::Rtl)
    );
}

#[test]
fn multi_run_rtl_paragraph_preserves_style_and_direction() {
    let measurer = times();
    let mut latin = ParagraphRun::plain("abc ", 10.0);
    latin.font = Some("Times-Roman".to_string());
    let mut hebrew = ParagraphRun::plain("\u{5e9}\u{5dc}\u{5d5}\u{5dd}", 10.0);
    hebrew.font = Some("Times-Roman".to_string());
    let lines = greedy_layout_with_direction(
        &[latin, hebrew],
        &measurer,
        1000.0,
        Alignment::Left,
        Some(RunDirection::Rtl),
    );
    let placed = &lines[0].placed_runs;
    assert_eq!(placed.len(), 3);
    assert_eq!(placed[0].run.text, " ");
    assert_eq!(placed[1].run.text, "\u{5e9}\u{5dc}\u{5d5}\u{5dd}");
    assert_eq!(placed[2].run.text, "abc");
    assert_eq!(placed[0].run.direction, Some(RunDirection::Rtl));
    assert_eq!(placed[1].run.direction, Some(RunDirection::Rtl));
    assert_eq!(placed[2].run.direction, Some(RunDirection::Ltr));
    assert!(placed[0].run.font.as_deref() == Some("Times-Roman"));
    assert!(placed[1].run.font.as_deref() == Some("Times-Roman"));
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
        title: "Text engine".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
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

fn single_block(document: &arrolio::psm::LayoutDocument) -> &TextBlock {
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

fn content_stream(bytes: &[u8]) -> String {
    let document = eikogram_pdf::parse(bytes).expect("rendered PDF parses");
    let object = document.objects.get(&4).expect("content stream object");
    match &object.value {
        eikogram_pdf::Value::Stream { bytes, .. } => String::from_utf8_lossy(bytes).into_owned(),
        other => panic!("content object is not a stream: {other:?}"),
    }
}

#[test]
fn psm_sets_rtl_direction_and_aligned_advances_for_hebrew_text() {
    let style = base_style();
    let flowable = TextFlowable::new(
        vec![style.run("\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}")],
        style.clone(),
    );
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    assert_eq!(block.lines.len(), 1);
    let Run::TextRun(run) = &block.lines[0].items[0] else {
        panic!("expected text run");
    };
    assert_eq!(run.direction, TextDirection::Rtl);
    assert_eq!(
        run.text.as_deref(),
        Some("\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}")
    );
    let advances = run.advances.as_ref().expect("advances");
    assert_eq!(
        advances.len(),
        "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}"
            .chars()
            .count()
    );
    assert!(advances.iter().all(|advance| advance.is_finite()));

    let flowable = TextFlowable::new(vec![style.run("hello world")], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    let Run::TextRun(run) = &block.lines[0].items[0] else {
        panic!("expected text run");
    };
    assert_eq!(run.direction, TextDirection::Ltr);
}

#[test]
fn psm_reorders_mixed_direction_runs_and_sets_per_run_direction() {
    let style = base_style();
    let mut rtl_run = ParagraphRun::plain("abc \u{5e9}\u{5dc}\u{5d5}\u{5dd}", 10.0);
    rtl_run.direction = Some(RunDirection::Rtl);
    let flowable = TextFlowable::new(vec![rtl_run], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = single_block(&document);
    assert_eq!(block.lines.len(), 1);
    let runs: Vec<(&str, TextDirection)> = block.lines[0]
        .items
        .iter()
        .map(|item| match item {
            Run::TextRun(run) => (run.text.as_deref().unwrap_or(""), run.direction),
            other => panic!("expected text run, got {other:?}"),
        })
        .collect();
    assert_eq!(
        runs,
        vec![
            (" \u{5e9}\u{5dc}\u{5d5}\u{5dd}", TextDirection::Rtl),
            ("abc", TextDirection::Ltr)
        ]
    );
    let Run::TextRun(second) = &block.lines[0].items[1] else {
        panic!("expected text run");
    };
    let offsets = second.offsets.as_ref().expect("offset run");
    assert!(offsets[0].x > 0.0);
}

#[test]
fn hebrew_run_flows_through_psm_pps_and_pdf_as_rtl() {
    let style = base_style();
    let flowable = TextFlowable::new(vec![style.run("\u{5e9}\u{5dc}\u{5d5}\u{5dd}")], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let pages = lower_psm(&document);
    let glyphs: Vec<&GlyphRun> = pages[0]
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::GlyphText { run } => Some(run),
            _ => None,
        })
        .collect();
    assert_eq!(glyphs.len(), 1);
    assert_eq!(glyphs[0].direction, TextDirection::Rtl);
    assert_eq!(
        glyphs[0].text.as_deref(),
        Some("\u{5e9}\u{5dc}\u{5d5}\u{5dd}")
    );
    assert_eq!(
        glyphs[0].advances.len(),
        "\u{5e9}\u{5dc}\u{5d5}\u{5dd}".chars().count()
    );

    let media = document.pages[0].media_box;
    let bytes = render_pdf(&pages[0], media.width, media.height).expect("renders");
    let content = content_stream(&bytes);
    // The standard font has no Hebrew glyphs, so each of the four
    // characters is encoded as a positioned `(?) Tj` glyph.
    assert_eq!(content.matches("(?) Tj").count(), 4, "{content}");
    assert!(content.contains("BT"), "{content}");
}

#[test]
fn pdf_reverses_glyphs_and_advances_for_rtl_runs() {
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
    let page = PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number: 1,
            page_master: Some("body".to_string()),
        },
        ops: vec![Op::GlyphText {
            run: GlyphRun {
                font: "F1".to_string(),
                glyphs: None,
                text: Some("abc".to_string()),
                advances: vec![6.0, 4.0, 2.0],
                offsets: None,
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
        resources: Resources {
            fonts: Some(fonts),
            images: None,
            colours: None,
            layers: None,
        },
        character_grid: None,
    };
    let bytes = render_pdf(&page, 100.0, 100.0).expect("renders");
    let content = content_stream(&bytes);
    let c = content.find("(c) Tj").expect("c glyph");
    let b = content.find("(b) Tj").expect("b glyph");
    let a = content.find("(a) Tj").expect("a glyph");
    assert!(c < b && b < a, "expected visual order c, b, a:\n{content}");
    // Advances follow their glyphs: c gets 2pt, b 4pt, a 6pt.
    assert!(content.contains("1 0 0 1 10 80 Tm"), "{content}");
    assert!(content.contains("1 0 0 1 12 80 Tm"), "{content}");
    assert!(content.contains("1 0 0 1 16 80 Tm"), "{content}");
}
