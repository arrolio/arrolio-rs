use std::collections::BTreeMap;

use arrolio::common::{Alignment, Direction, Length, TextOrientation, WritingMode};
use arrolio::engine::{layout_flowables, layout_flowables_with_context, layout_text};
use arrolio::flow_context::FlowContext;
use arrolio::flowables::{
    Flowable, LineBreak, PageBreak, PageSequenceStart, TextFlowable, TextStyle,
};
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::layoutspec::{
    CounterSpec, Generated, LayoutSpec, Margins, PageMaster, PageSize, PageSizeName,
};
use arrolio::numerals::chinese_numeral;
use arrolio::pps::{lower_psm, Op};
use arrolio::psm::{BoxItem, DocumentInfo, Orientation, Run, TextBlock, TextRun};
use arrolio::resolver::{format_counter, resolve_page_counters};
use arrolio::style::{Definition, Loader};
use arrolio::textlayout::knuth_plass::knuth_plass_layout;
use arrolio::textlayout::vertical::{
    layout_vertical_with, vertical_punctuation_offset, VerticalLayoutOptions,
};
use arrolio::textlayout::{break_opportunities, greedy_layout, kinsoku, BreakKind, ParagraphRun};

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
        title: "CJK typography".to_string(),
        lang: "zh-Hant".to_string(),
        direction: Direction::Ltr,
    }
}

/// Unknown font: 0.5em horizontal advance per character (5pt at 10pt),
/// 1em vertical advance for upright glyphs, 12pt line height.
fn uniform_measurer() -> GlyphMeasurer {
    GlyphMeasurer::new("Test-CJK")
}

fn uniform_style() -> TextStyle {
    TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        ..TextStyle::default()
    }
}

fn soft_offsets(text: &str) -> Vec<usize> {
    let runs = vec![ParagraphRun::plain(text, 10.0)];
    break_opportunities(&runs, &uniform_measurer())
        .into_iter()
        .filter(|opportunity| opportunity.kind == BreakKind::Soft)
        .map(|opportunity| opportunity.char_offset)
        .collect()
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

fn line_texts(lines: &[arrolio::textlayout::Line]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            line.placed_runs
                .iter()
                .map(|placed| placed.run.text.as_str())
                .collect()
        })
        .collect()
}

#[test]
fn kinsoku_prohibition_classes_cover_cjk_punctuation() {
    for character in [
        '。', '、', '，', '．', '：', '；', '？', '！', '」', '』', '）', '】', '》', '〕', '…',
        '‥', '々', 'ー', 'っ', 'ャ',
    ] {
        assert!(
            kinsoku::line_start_prohibited(character),
            "expected line-start-prohibited: {character:?}"
        );
    }
    for character in ['漢', 'あ', 'a', '1', '「', '（'] {
        assert!(
            !kinsoku::line_start_prohibited(character),
            "expected line-start-allowed: {character:?}"
        );
    }
    for character in ['「', '『', '（', '【', '《', '〈', '〔', '“', '‘'] {
        assert!(
            kinsoku::line_end_prohibited(character),
            "expected line-end-prohibited: {character:?}"
        );
    }
    for character in ['」', '。', '漢', 'a', '1'] {
        assert!(
            !kinsoku::line_end_prohibited(character),
            "expected line-end-allowed: {character:?}"
        );
    }
}

#[test]
fn kinsoku_removes_breaks_before_closing_and_after_opening_punctuation() {
    // A naive UAX #14 break before 。 or 」 would start a line with a
    // closing mark.
    let offsets = soft_offsets("あ。」世界");
    assert!(!offsets.contains(&1), "break before 。: {offsets:?}");
    assert!(!offsets.contains(&2), "break before 」: {offsets:?}");
    assert!(offsets.contains(&3), "break after 」 allowed: {offsets:?}");

    // No break after 「 and none before 」.
    assert!(
        soft_offsets("「あ」").is_empty(),
        "{:?}",
        soft_offsets("「あ」")
    );
    let offsets = soft_offsets("あ。（");
    assert!(!offsets.contains(&1), "break before 。: {offsets:?}");

    // Greedy push-out (追い出し): the ideograph travels down with the
    // punctuation instead of the punctuation starting the next line.
    let runs = vec![ParagraphRun::plain("あ。」世界", 10.0)];
    let lines = greedy_layout(&runs, &uniform_measurer(), 5.0, Alignment::Left);
    let texts = line_texts(&lines);
    assert_eq!(texts.first().map(String::as_str), Some("あ。」"));
    for text in &texts {
        let first = text.chars().next().expect("non-empty line");
        let last = text.chars().last().expect("non-empty line");
        assert!(
            !kinsoku::line_start_prohibited(first),
            "line starts with prohibited {first:?}: {texts:?}"
        );
        assert!(
            !kinsoku::line_end_prohibited(last),
            "line ends with prohibited {last:?}: {texts:?}"
        );
    }

    // Optimal (Knuth-Plass) breaking applies the same kinsoku filter.
    let lines = knuth_plass_layout(&runs, &uniform_measurer(), 10.0, Alignment::Left);
    for text in line_texts(&lines) {
        let first = text.chars().next().expect("non-empty line");
        let last = text.chars().last().expect("non-empty line");
        assert!(!kinsoku::line_start_prohibited(first), "{text:?}");
        assert!(!kinsoku::line_end_prohibited(last), "{text:?}");
    }

    // The vertical layout uses the same breaker: a column never begins
    // with a closing mark.
    let vertical = layout_vertical_with(
        &[ParagraphRun::plain("あ。い", 10.0)],
        &uniform_measurer(),
        WritingMode::TbRl,
        10.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
        VerticalLayoutOptions::default(),
    );
    let columns: Vec<String> = vertical
        .columns
        .iter()
        .map(|column| {
            column
                .line
                .placed_runs
                .iter()
                .map(|placed| placed.run.text.as_str())
                .collect()
        })
        .collect();
    assert_eq!(columns, vec!["あ。", "い"]);
    assert!(columns.iter().all(|text| !text
        .chars()
        .next()
        .is_some_and(kinsoku::line_start_prohibited)));
}

#[test]
fn adjacent_punctuation_compression_halves_the_first_mark() {
    let measurer = uniform_measurer();
    // 。 followed by another full-width punctuation mark: 。 advances
    // 2.5pt instead of 5pt → 2.5 + 5 + 5 = 12.5.
    let runs = vec![ParagraphRun::plain("。」漢", 10.0)];
    let lines = greedy_layout(&runs, &measurer, 100.0, Alignment::Left);
    assert_eq!(lines.len(), 1);
    assert!(
        (lines[0].width - 12.5).abs() < 1e-9,
        "expected 12.5, got {}",
        lines[0].width
    );
    let lines = knuth_plass_layout(&runs, &measurer, 100.0, Alignment::Left);
    assert_eq!(lines.len(), 1);
    assert!(
        (lines[0].width - 12.5).abs() < 1e-9,
        "expected 12.5, got {}",
        lines[0].width
    );

    // Non-punctuation CJK and Latin-only text are unchanged.
    let han = vec![ParagraphRun::plain("漢字", 10.0)];
    let lines = greedy_layout(&han, &measurer, 100.0, Alignment::Left);
    assert!((lines[0].width - 10.0).abs() < 1e-9);
    let latin = vec![ParagraphRun::plain("ab", 10.0)];
    let lines = greedy_layout(&latin, &measurer, 100.0, Alignment::Left);
    assert!((lines[0].width - 10.0).abs() < 1e-9);
}

#[test]
fn line_end_punctuation_compression_lets_a_punctuated_line_fit() {
    let measurer = uniform_measurer();
    let runs = vec![ParagraphRun::plain("你好。", 10.0)];
    // Uncompressed 5+5+5 = 15; the line-ending 。 compresses to 2.5 so
    // the line fits a 12.5pt measure.
    let lines = greedy_layout(&runs, &measurer, 12.5, Alignment::Left);
    let texts = line_texts(&lines);
    assert_eq!(texts, vec!["你好。"]);
    assert!((lines[0].width - 12.5).abs() < 1e-9);

    let lines = knuth_plass_layout(&runs, &measurer, 12.5, Alignment::Left);
    let texts = line_texts(&lines);
    assert_eq!(texts, vec!["你好。"]);
    assert!((lines[0].width - 12.5).abs() < 1e-9);

    // At 12.4pt the line no longer fits and breaks before 好.
    let lines = greedy_layout(&runs, &measurer, 12.4, Alignment::Left);
    assert_eq!(line_texts(&lines), vec!["你", "好。"]);

    // Horizontal PSM advances reflect the compression: the final 。 gets
    // half its 5pt advance.
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("你好。", 10.0)], uniform_style());
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = body_block(&document);
    let runs = text_runs(block);
    let run = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("你好。"))
        .expect("text run");
    let advances = run.advances.as_ref().expect("advances");
    assert_eq!(advances.len(), 3);
    assert!((advances[0] - 5.0).abs() < 1e-9);
    assert!((advances[1] - 5.0).abs() < 1e-9);
    assert!(
        (advances[2] - 2.5).abs() < 1e-9,
        "line-ending 。 advance: {advances:?}"
    );

    // Vertical PSM advances compress the column-ending 。 too (vertical
    // advance 10pt → 5pt) and split it into its own placed run.
    let style = TextStyle {
        writing_mode: WritingMode::TbRl,
        ..uniform_style()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("你好。", 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    let punct = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("。"))
        .expect("punctuation run");
    let advances = punct.advances.as_ref().expect("advances");
    assert_eq!(advances.len(), 1);
    assert!(
        (advances[0] - 5.0).abs() < 1e-9,
        "line-ending vertical 。 advance: {advances:?}"
    );
}

#[test]
fn vertical_layout_autospace_adds_quarter_em_between_han_and_latin() {
    let measurer = uniform_measurer();
    let options = VerticalLayoutOptions {
        text_orientation: TextOrientation::Mixed,
        combine_upright: None,
        text_autospace: true,
    };
    let runs = vec![ParagraphRun::plain("漢abc字", 10.0)];
    let auto = layout_vertical_with(
        &runs,
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
        options,
    );
    // 漢 10 + gap 2.5 + abc 15 + gap 2.5 + 字 10 = 40.
    assert!(
        (auto.columns[0].line.width - 40.0).abs() < 1e-9,
        "expected 40, got {}",
        auto.columns[0].line.width
    );
    let off = layout_vertical_with(
        &runs,
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
        VerticalLayoutOptions::default(),
    );
    assert!((off.columns[0].line.width - 35.0).abs() < 1e-9);
    let knuth = layout_vertical_with(
        &runs,
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::KnuthPlass,
        options,
    );
    assert!(
        (knuth.columns[0].line.width - 40.0).abs() < 1e-9,
        "expected 40, got {}",
        knuth.columns[0].line.width
    );

    // Latin-only and Han-only text have no gaps.
    let latin = layout_vertical_with(
        &[ParagraphRun::plain("abc", 10.0)],
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
        options,
    );
    assert!((latin.columns[0].line.width - 15.0).abs() < 1e-9);
    let han = layout_vertical_with(
        &[ParagraphRun::plain("漢字", 10.0)],
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
        options,
    );
    assert!((han.columns[0].line.width - 20.0).abs() < 1e-9);

    // Vertical PSM advances carry the gap across segmented Han/Latin runs.
    let style = TextStyle {
        writing_mode: WritingMode::TbRl,
        text_autospace: true,
        ..uniform_style()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢abc字", 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    let texts: Vec<&str> = runs.iter().filter_map(|run| run.text.as_deref()).collect();
    assert_eq!(texts, vec!["漢", "abc", "字"]);
    let han_run = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("漢"))
        .expect("Han run");
    let advances = han_run.advances.as_ref().expect("advances");
    assert!(
        (advances[0] - 12.5).abs() < 1e-9,
        "Han→Latin gap: {advances:?}"
    );
    let latin_run = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("abc"))
        .expect("Latin run");
    let advances = latin_run.advances.as_ref().expect("advances");
    assert_eq!(advances.len(), 3);
    assert!((advances[0] - 5.0).abs() < 1e-9);
    assert!((advances[1] - 5.0).abs() < 1e-9);
    assert!(
        (advances[2] - 7.5).abs() < 1e-9,
        "Latin→Han gap: {advances:?}"
    );

    // Horizontal flowables honour TextStyle.text_autospace as well.
    let style = TextStyle {
        text_autospace: true,
        ..uniform_style()
    };
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("漢a字", 10.0)], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = body_block(&document);
    let run = text_runs(block)[0];
    let advances = run.advances.as_ref().expect("advances");
    assert_eq!(advances.len(), 3);
    assert!((advances[0] - 7.5).abs() < 1e-9);
    assert!((advances[1] - 7.5).abs() < 1e-9);
    assert!((advances[2] - 5.0).abs() < 1e-9);
    assert!(
        (block.lines[0].size.width - 20.0).abs() < 1e-6,
        "line width: {}",
        block.lines[0].size.width
    );
    assert_eq!(
        block.style.as_ref().and_then(|style| style.text_autospace),
        Some(true)
    );

    for text in ["abc", "漢字"] {
        let flowable = TextFlowable::new(
            vec![ParagraphRun::plain(text, 10.0)],
            TextStyle {
                text_autospace: true,
                ..uniform_style()
            },
        );
        let document = layout_text(&master(), "body", &[flowable], document_info());
        let block = body_block(&document);
        let advances = text_runs(block)[0].advances.as_ref().expect("advances");
        assert!(
            advances.iter().all(|advance| (advance - 5.0).abs() < 1e-9),
            "{text}: {advances:?}"
        );
    }
}

#[test]
fn style_definition_and_css_parse_text_autospace() {
    let registry = Loader::load(
        "cjk:\n  text_autospace: true\ncss:\n  text-autospace: ideograph-alpha\nnone:\n  text_autospace: false\n",
    )
    .expect("YAML loads");
    let cjk = registry.resolve("cjk");
    assert!(cjk.text_autospace);
    assert!(registry.resolve("css").text_autospace);
    assert!(!registry.resolve("none").text_autospace);
    assert!(!Definition::default().text_autospace);
    assert!(TextStyle::from(&cjk).text_autospace);
    let map = cjk.to_map();
    assert_eq!(Definition::from_map(&map), cjk);

    let compiled = arrolio::css::compile(
        "p { text-autospace: ideograph-alpha; }\nh1 { text-autospace: none; }\nh2 { text-autospace: ideograph-alpha ideograph-numeric; }",
    );
    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    assert_eq!(
        styles.get("p").and_then(|style| style.text_autospace),
        Some(true)
    );
    assert_eq!(
        styles.get("h1").and_then(|style| style.text_autospace),
        Some(false)
    );
    assert_eq!(
        styles.get("h2").and_then(|style| style.text_autospace),
        Some(true)
    );
}

#[test]
fn vertical_punctuation_offsets_place_marks_at_the_upper_right() {
    let shift = vertical_punctuation_offset('。', 10.0).expect("。 offset");
    assert!(shift.x > 0.0, "shift right: {shift:?}");
    assert!(shift.y < 0.0, "shift up: {shift:?}");
    assert_eq!(vertical_punctuation_offset('、', 10.0), Some(shift));
    assert!(vertical_punctuation_offset('，', 10.0).is_some());
    assert_eq!(vertical_punctuation_offset('漢', 10.0), None);
    assert_eq!(vertical_punctuation_offset('a', 10.0), None);

    let style = TextStyle {
        writing_mode: WritingMode::TbRl,
        ..uniform_style()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢。字", 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );
    let block = body_block(&document);
    let runs = text_runs(block);
    let texts: Vec<&str> = runs.iter().filter_map(|run| run.text.as_deref()).collect();
    assert_eq!(texts, vec!["漢", "。", "字"]);

    let punct = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("。"))
        .expect("punctuation run");
    assert_eq!(punct.direction, arrolio::psm::TextDirection::Ttb);
    assert_eq!(punct.orientation, Orientation::Upright);
    let offsets = punct.offsets.as_ref().expect("punctuation offsets");
    assert_eq!(offsets.len(), 1);
    // Cell origin after the preceding upright glyph (10pt advance) plus
    // the upper-right placement shift.
    assert!((offsets[0].x - shift.x).abs() < 1e-9, "{offsets:?}");
    assert!(
        (offsets[0].y - (10.0 + shift.y)).abs() < 1e-9,
        "{offsets:?}"
    );

    let han = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("漢"))
        .expect("Han run");
    assert!(han.offsets.is_none(), "first upright glyph has no offset");
    let zi = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("字"))
        .expect("second Han run");
    let zi_offsets = zi.offsets.as_ref().expect("second glyph offset");
    assert!((zi_offsets[0].x - 0.0).abs() < 1e-9);
    assert!((zi_offsets[0].y - 20.0).abs() < 1e-9);

    // The uniform offset is folded into the PPS glyph baseline so the
    // placement shift actually renders.
    let pages = lower_psm(&document);
    let glyphs: Vec<&arrolio::pps::GlyphRun> = pages[0]
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::GlyphText { run } => Some(run),
            _ => None,
        })
        .collect();
    let punct_glyph = glyphs
        .iter()
        .find(|run| run.text.as_deref() == Some("。"))
        .expect("punctuation glyph run");
    let line_baseline = block.lines[0].baseline;
    assert!(
        (punct_glyph.baseline.x - (line_baseline.x + offsets[0].x)).abs() < 1e-6,
        "{:?} vs {:?}",
        punct_glyph.baseline,
        line_baseline
    );
    assert!(
        (punct_glyph.baseline.y - (line_baseline.y + offsets[0].y)).abs() < 1e-6,
        "{:?} vs {:?}",
        punct_glyph.baseline,
        line_baseline
    );

    // Rotated Latin runs keep their orientation and are not split.
    let style = TextStyle {
        writing_mode: WritingMode::TbRl,
        ..uniform_style()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢abc", 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    let latin = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("abc"))
        .expect("Latin run");
    assert_eq!(latin.orientation, Orientation::Rotated);
    assert_eq!(latin.direction, arrolio::psm::TextDirection::Ttb);
}

#[test]
fn chinese_numerals_and_counter_styles() {
    let cases = [
        (0, "零"),
        (1, "一"),
        (2, "二"),
        (9, "九"),
        (10, "十"),
        (11, "十一"),
        (20, "二十"),
        (21, "二十一"),
        (30, "三十"),
        (100, "一百"),
        (101, "一百零一"),
        (105, "一百零五"),
        (110, "一百一十"),
        (111, "一百一十一"),
        (1000, "一千"),
        (1001, "一千零一"),
        (1010, "一千零一十"),
        (1100, "一千一百"),
        (10000, "一萬"),
        (10001, "一萬零一"),
        (10100, "一萬零一百"),
        (11000, "一萬一千"),
        (100000, "十萬"),
        (1000000, "一百萬"),
        (100000000, "一億"),
    ];
    for (value, expected) in cases {
        assert_eq!(chinese_numeral(value), expected, "value {value}");
    }
    for value in 1..=30 {
        let text = chinese_numeral(value);
        assert!(!text.is_empty(), "value {value}");
    }

    assert_eq!(format_counter(1, Some("chinese")), "一");
    assert_eq!(format_counter(12, Some("cjk")), "十二");
    assert_eq!(format_counter(12, None), "12");
    assert_eq!(format_counter(4, Some("lower-roman")), "iv");

    let generated = Generated {
        counters: Some(vec![CounterSpec {
            name: "page".to_string(),
            style: Some("chinese".to_string()),
            initial: None,
        }]),
        string_set: None,
        targets: None,
        bookmarks: None,
        index: None,
        extra: Default::default(),
    };
    let pages = resolve_page_counters(Some(&generated), 3);
    assert_eq!(pages[0].get("page").map(String::as_str), Some("一"));
    assert_eq!(pages[1].get("page").map(String::as_str), Some("二"));
    assert_eq!(pages[2].get("page").map(String::as_str), Some("三"));
}

fn chinese_page_number_spec() -> LayoutSpec {
    let mut page_masters = BTreeMap::new();
    page_masters.insert("body".to_string(), master());
    LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters,
        styles: None,
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: Some(Generated {
            counters: Some(vec![CounterSpec {
                name: "page".to_string(),
                style: Some("chinese".to_string()),
                initial: None,
            }]),
            string_set: None,
            targets: None,
            bookmarks: None,
            index: None,
            extra: Default::default(),
        }),
        layers: None,
        hierarchy: None,
        publication: None,
    }
}

#[test]
fn page_furniture_counter_page_formats_chinese_numerals() {
    let spec = chinese_page_number_spec();
    let text = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("word", 10.0)],
        TextStyle::default(),
    ));
    let flowables = vec![
        Flowable::PageSequence(
            PageSequenceStart::new("body").with_footer_template("counter(page)"),
        ),
        text.clone(),
        Flowable::PageBreak(PageBreak::new()),
        text,
    ];
    let mut context = FlowContext::new();
    let document = layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        Some(&spec),
        &mut context,
    );
    assert_eq!(document.pages.len(), 2);
    assert_eq!(context.pages[0].footer_text.as_deref(), Some("一"));
    assert_eq!(context.pages[1].footer_text.as_deref(), Some("二"));
}

#[test]
fn punctuation_placement_offsets_are_points_in_psm_coordinates() {
    // Sanity check of the coordinate convention: canonical top-left
    // coordinates (x right, y down), so "upper-right" is +x, -y.
    let shift = vertical_punctuation_offset('。', 12.0).expect("offset");
    assert!((shift.x - 6.0).abs() < 1e-9, "{shift:?}");
    assert!((shift.y - -1.2).abs() < 1e-9, "{shift:?}");
}
