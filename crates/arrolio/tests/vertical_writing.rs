use std::collections::BTreeMap;

use arrolio::common::{
    Alignment, Direction, Length, Rect, TextCombineUpright, TextOrientation, WritingMode,
};
use arrolio::engine::layout_flowables;
use arrolio::flowables::{Flowable, LineBreak, TextFlowable, TextStyle};
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::{lower_psm, Op};
use arrolio::psm::{
    BoxItem, DocumentInfo, LayoutDocument, Orientation, Run, TextBlock, TextDirection, TextRun,
};
use arrolio::render_pdf::render_pdf;
use arrolio::style::{Definition, Loader, StyleValue};
use arrolio::textlayout::vertical::{layout_vertical, orientation_for_text, segment_runs, upright};
use arrolio::textlayout::ParagraphRun;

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

fn narrow_master() -> PageMaster {
    PageMaster {
        margins: Margins::Single(Length::Integer(250)),
        ..master()
    }
}

fn body() -> Rect {
    *master().geometry("body").body().expect("body region")
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Vertical writing".to_string(),
        lang: "zh-Hant".to_string(),
        direction: Direction::Ltr,
    }
}

/// A style with deterministic metrics for CJK test strings: an unknown
/// font name measures every character at 0.5em (5pt at 10pt) and has a
/// 10pt * 1.2 = 12pt line height.
fn vertical_style(writing_mode: WritingMode) -> TextStyle {
    TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        writing_mode,
        ..TextStyle::default()
    }
}

fn body_block(document: &LayoutDocument) -> &TextBlock {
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

fn content_stream(bytes: &[u8]) -> String {
    let document = claricle_pdf::parse(bytes).expect("rendered PDF parses");
    let object = document.objects.get(&4).expect("content stream object");
    match &object.value {
        claricle_pdf::Value::Stream { bytes, .. } => String::from_utf8_lossy(bytes).into_owned(),
        other => panic!("content object is not a stream: {other:?}"),
    }
}

#[test]
fn uax50_default_orientation_classification() {
    for character in [
        '漢',
        '字',
        'あ',
        'ア',
        '한',
        '、',
        '。',
        '「',
        '」',
        '〜',
        'ー',
        'Ａ',
        '）',
        '\u{3000}',
        '\u{20000}',
    ] {
        assert!(
            upright(character),
            "expected upright: {character:?} U+{:04X}",
            character as u32
        );
    }
    for character in ['1', 'a', 'Z', '—', 'A', 'Ω', 'Ж', 'ｱ', ' ', '.'] {
        assert!(
            !upright(character),
            "expected rotated: {character:?} U+{:04X}",
            character as u32
        );
    }
}

#[test]
fn segmentation_splits_runs_at_orientation_boundaries_preserving_style() {
    let mut run = ParagraphRun::plain("漢字abc漢", 10.0);
    run.font = Some("Test-CJK".to_string());
    run.underline = true;
    run.fill_color = Some("#123456".to_string());

    let segments = segment_runs(std::slice::from_ref(&run));
    let texts: Vec<&str> = segments
        .iter()
        .map(|segment| segment.run.text.as_str())
        .collect();
    assert_eq!(texts, vec!["漢字", "abc", "漢"]);
    assert_eq!(segments[0].orientation, Orientation::Upright);
    assert_eq!(segments[1].orientation, Orientation::Rotated);
    assert_eq!(segments[2].orientation, Orientation::Upright);
    for segment in &segments {
        assert_eq!(segment.run.font.as_deref(), Some("Test-CJK"));
        assert_eq!(segment.run.font_size, 10.0);
        assert!(segment.run.underline);
        assert_eq!(segment.run.fill_color.as_deref(), Some("#123456"));
    }

    assert_eq!(orientation_for_text("漢"), Some(Orientation::Upright));
    assert_eq!(orientation_for_text("a"), Some(Orientation::Rotated));
    assert_eq!(orientation_for_text(""), None);
    assert!(segment_runs(&[ParagraphRun::plain("", 10.0)]).is_empty());
}

#[test]
fn vertical_layout_orders_columns_by_writing_mode() {
    let measurer = GlyphMeasurer::new("Test-CJK");
    let runs = vec![ParagraphRun::plain("漢字漢字漢字漢字漢字", 10.0)];

    let tb_rl = layout_vertical(
        &runs,
        &measurer,
        WritingMode::TbRl,
        20.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
    );
    // The unknown Test-CJK font falls back to an em vertical advance
    // (10pt at 10pt) for upright glyphs — vertical layout measures with
    // vertical metrics, not the horizontal 0.5em width — so each 20pt
    // column fits two ideographs.
    assert_eq!(tb_rl.columns.len(), 5);
    assert!((tb_rl.width - 60.0).abs() < 1e-9);
    assert!((tb_rl.height - 20.0).abs() < 1e-9);
    let xs: Vec<f64> = tb_rl.columns.iter().map(|column| column.x).collect();
    assert!(xs.windows(2).all(|pair| pair[0] > pair[1]), "{xs:?}");
    assert!((xs[0] - 48.0).abs() < 1e-9);
    let column_texts: Vec<String> = tb_rl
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
    assert_eq!(column_texts, vec!["漢字", "漢字", "漢字", "漢字", "漢字"]);
    assert!(tb_rl
        .columns
        .iter()
        .all(|column| (column.width - 12.0).abs() < 1e-9));

    let tb_lr = layout_vertical(
        &runs,
        &measurer,
        WritingMode::TbLr,
        20.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
    );
    let xs: Vec<f64> = tb_lr.columns.iter().map(|column| column.x).collect();
    assert!(xs.windows(2).all(|pair| pair[0] < pair[1]), "{xs:?}");
    assert!((xs[0] - 0.0).abs() < 1e-9);
}

#[test]
fn style_definition_parses_writing_mode_keys_and_keywords() {
    let registry = Loader::load(
        "vertical:\n  font_name: Times-Roman\n  writing-mode: vertical-rl\nchild:\n  parent: vertical\n  writing_mode: tb_lr\n",
    )
    .expect("YAML loads");
    let vertical = registry.resolve("vertical");
    assert_eq!(vertical.writing_mode, Some(WritingMode::TbRl));
    let map = vertical.to_map();
    assert_eq!(
        map.get("writing_mode"),
        Some(&StyleValue::Str("tb_rl".to_string()))
    );
    assert_eq!(Definition::from_map(&map), vertical);
    assert_eq!(TextStyle::from(&vertical).writing_mode, WritingMode::TbRl);
    assert_eq!(
        registry.resolve("child").writing_mode,
        Some(WritingMode::TbLr)
    );

    let inherited = Loader::load("base:\n  writing_mode: vertical-lr\nchild:\n  parent: base\n")
        .expect("YAML loads");
    assert_eq!(
        inherited.resolve("child").writing_mode,
        Some(WritingMode::TbLr)
    );

    for (raw, expected) in [
        ("lr_tb", WritingMode::LrTb),
        ("rl_tb", WritingMode::RlTb),
        ("tb_rl", WritingMode::TbRl),
        ("tb_lr", WritingMode::TbLr),
        ("horizontal-tb", WritingMode::LrTb),
        ("vertical-rl", WritingMode::TbRl),
        ("vertical-lr", WritingMode::TbLr),
        ("lr", WritingMode::LrTb),
        ("rl", WritingMode::RlTb),
        ("tb", WritingMode::TbRl),
    ] {
        let definition = Definition::from_pairs([("writing-mode", StyleValue::from(raw))]);
        assert_eq!(definition.writing_mode, Some(expected), "{raw}");
    }
    assert_eq!(Definition::default().writing_mode, None);
    assert_eq!(TextStyle::default().writing_mode, WritingMode::LrTb);
    assert_eq!(
        vertical
            .with([("writing_mode", StyleValue::from("tb_lr"))])
            .writing_mode,
        Some(WritingMode::TbLr)
    );
    assert_eq!(
        Definition::from_pairs([("writing_mode", StyleValue::from("sideways"))]).writing_mode,
        None
    );
}

#[test]
fn engine_lays_out_tb_rl_text_as_right_to_left_columns_with_ttb_runs() {
    let text = "漢字abc".repeat(50);
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(text.clone(), 10.0)],
        vertical_style(WritingMode::TbRl),
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    assert_eq!(document.pages.len(), 1);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );

    let page_height = document.pages[0].media_box.height;
    let body = body();
    let body_top = page_height - (body.y + body.height);
    let line_height = 12.0;

    let block = body_block(&document);
    assert!(
        block.lines.len() >= 2,
        "expected multiple columns, got {}",
        block.lines.len()
    );
    let x_positions: Vec<f64> = block.lines.iter().map(|line| line.baseline.x).collect();
    assert!(
        x_positions.windows(2).all(|pair| pair[0] > pair[1]),
        "{x_positions:?}"
    );
    for pair in x_positions.windows(2) {
        assert!((pair[0] - pair[1] - line_height).abs() < 1e-6);
    }
    for line in &block.lines {
        assert!((line.baseline.y - body_top).abs() < 1e-6);
        assert!((line.size.width - line_height).abs() < 1e-6);
        assert!((line.size.height - body.height).abs() < 1e-6);
    }
    assert!((block.rect.x + block.rect.width - (body.x + body.width)).abs() < 1e-6);
    assert!((block.rect.y - body_top).abs() < 1e-6);
    assert!((block.rect.height - body.height).abs() < 1e-6);
    assert!((block.rect.width - block.lines.len() as f64 * line_height).abs() < 1e-6);
    assert_eq!(
        block.style.as_ref().and_then(|style| style.writing_mode),
        Some(WritingMode::TbRl)
    );

    let runs = text_runs(block);
    let mut reconstructed = String::new();
    let mut upright_runs = 0;
    let mut rotated_runs = 0;
    for run in &runs {
        assert_eq!(run.direction, TextDirection::Ttb);
        let run_text = run.text.as_deref().expect("run text");
        reconstructed.push_str(run_text);
        for character in run_text.chars() {
            assert_eq!(
                upright(character),
                run.orientation == Orientation::Upright,
                "orientation mismatch for {character:?}"
            );
        }
        match run.orientation {
            Orientation::Upright => upright_runs += 1,
            Orientation::Rotated => rotated_runs += 1,
        }
        assert_eq!(
            run.advances.as_ref().map(Vec::len),
            Some(run_text.chars().count())
        );
    }
    assert_eq!(reconstructed, text);
    assert!(upright_runs > 0);
    assert!(rotated_runs > 0);
}

#[test]
fn engine_lays_out_tb_lr_text_left_to_right() {
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢字abc".repeat(50), 10.0)],
        vertical_style(WritingMode::TbLr),
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    assert!(block.lines.len() >= 2);
    let x_positions: Vec<f64> = block.lines.iter().map(|line| line.baseline.x).collect();
    assert!(
        x_positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{x_positions:?}"
    );
    let body = body();
    assert!((block.rect.x - body.x).abs() < 1e-6);
    assert_eq!(
        block.style.as_ref().and_then(|style| style.writing_mode),
        Some(WritingMode::TbLr)
    );
}

#[test]
fn engine_splits_vertical_columns_across_pages_when_wider_than_body() {
    let text = "漢".repeat(700);
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(text.clone(), 10.0)],
        vertical_style(WritingMode::TbRl),
    ));
    let document = layout_flowables(&narrow_master(), "body", &[flowable], document_info(), None);
    assert_eq!(document.pages.len(), 3);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );

    let body = *narrow_master()
        .geometry("body")
        .body()
        .expect("body region");
    let mut reconstructed = String::new();
    let mut columns_per_page = Vec::new();
    for page in &document.pages {
        let region = page
            .regions
            .iter()
            .find(|region| region.name == "body")
            .expect("body region");
        let item = region.items.first().expect("body item");
        let BoxItem::TextBlock(block) = item else {
            panic!("expected text block, got {item:?}");
        };
        columns_per_page.push(block.lines.len());
        let xs: Vec<f64> = block.lines.iter().map(|line| line.baseline.x).collect();
        assert!(
            xs.windows(2).all(|pair| pair[0] > pair[1]),
            "columns must progress right-to-left: {xs:?}"
        );
        for line in &block.lines {
            for run in &line.items {
                if let Run::TextRun(run) = run {
                    reconstructed.push_str(run.text.as_deref().unwrap_or_default());
                }
            }
        }
        assert!((block.rect.x + block.rect.width - (body.x + body.width)).abs() < 1e-6);
    }
    assert_eq!(columns_per_page, vec![7, 7, 7]);
    assert_eq!(reconstructed, text);
}

#[test]
fn vertical_blocks_consume_body_width_for_subsequent_flow() {
    let vertical = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢字", 10.0)],
        vertical_style(WritingMode::TbRl),
    ));
    let horizontal_style = TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        ..TextStyle::default()
    };
    let horizontal = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("alpha beta", 10.0)],
        horizontal_style,
    ));
    let document = layout_flowables(
        &master(),
        "body",
        &[vertical, horizontal],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    let page = &document.pages[0];
    let region = page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    assert_eq!(region.items.len(), 2);
    let (BoxItem::TextBlock(vertical_block), BoxItem::TextBlock(horizontal_block)) =
        (&region.items[0], &region.items[1])
    else {
        panic!("expected two text blocks, got {:?}", region.items);
    };
    let body = body();
    let line_height = 12.0;
    assert!(
        (vertical_block.rect.x + vertical_block.rect.width - (body.x + body.width)).abs() < 1e-6
    );
    assert!((horizontal_block.rect.width - (body.width - line_height)).abs() < 1e-6);
}

#[test]
fn vertical_text_flows_through_psm_pps_and_pdf_with_vertical_matrices() {
    let style = TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        writing_mode: WritingMode::TbRl,
        ..TextStyle::default()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢字abc", 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    assert!(runs.iter().any(|run| {
        run.text.as_deref() == Some("漢字")
            && run.orientation == Orientation::Upright
            && run.direction == TextDirection::Ttb
    }));
    assert!(runs.iter().any(|run| {
        run.text.as_deref() == Some("abc")
            && run.orientation == Orientation::Rotated
            && run.direction == TextDirection::Ttb
    }));

    let pages = lower_psm(&document);
    let glyphs: Vec<&arrolio::pps::GlyphRun> = pages[0]
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::GlyphText { run } => Some(run),
            _ => None,
        })
        .collect();
    assert!(glyphs
        .iter()
        .any(|run| run.direction == TextDirection::Ttb && run.orientation == Orientation::Upright));
    assert!(glyphs
        .iter()
        .any(|run| run.direction == TextDirection::Ttb && run.orientation == Orientation::Rotated));

    let media = document.pages[0].media_box;
    let bytes = render_pdf(&pages[0], media.width, media.height).expect("renders vertical PDF");
    assert!(bytes.starts_with(b"%PDF-"));
    let content = content_stream(&bytes);
    assert!(
        content.contains("0 -1 1 0"),
        "upright Ttb matrix missing:\n{content}"
    );
    assert!(
        content.contains("0 1 -1 0"),
        "rotated matrix missing:\n{content}"
    );
    assert!(content.contains("(a) Tj"), "{content}");
}

#[test]
fn style_definition_parses_text_orientation_and_combine_upright() {
    let registry = Loader::load(
        "vertical:\n  font_name: Times-Roman\n  text-orientation: upright\n  text-combine-upright: digits 2\nchild:\n  parent: vertical\n  text_orientation: sideways-right\n",
    )
    .expect("YAML loads");
    let vertical = registry.resolve("vertical");
    assert_eq!(vertical.text_orientation, Some(TextOrientation::Upright));
    assert_eq!(
        vertical.text_combine_upright,
        Some(TextCombineUpright::Digits(2))
    );
    let map = vertical.to_map();
    assert_eq!(
        map.get("text_orientation"),
        Some(&StyleValue::Str("upright".to_string()))
    );
    assert_eq!(
        map.get("text_combine_upright"),
        Some(&StyleValue::Str("digits 2".to_string()))
    );
    assert_eq!(Definition::from_map(&map), vertical);
    let child = registry.resolve("child");
    assert_eq!(child.text_orientation, Some(TextOrientation::Sideways));
    assert_eq!(
        child.text_combine_upright,
        Some(TextCombineUpright::Digits(2))
    );
    let text_style = TextStyle::from(&vertical);
    assert_eq!(text_style.text_orientation, TextOrientation::Upright);
    assert_eq!(
        text_style.combine_upright,
        Some(TextCombineUpright::Digits(2))
    );
    assert_eq!(Definition::default().text_orientation, None);
    assert_eq!(Definition::default().text_combine_upright, None);
    assert_eq!(
        Definition::from_pairs([("text-orientation", StyleValue::from("sideways"))])
            .text_orientation,
        Some(TextOrientation::Sideways)
    );
    assert_eq!(
        Definition::from_pairs([("text-combine-upright", StyleValue::from("none"))])
            .text_combine_upright,
        None
    );
    assert_eq!(
        TextStyle::default().text_orientation,
        TextOrientation::Mixed
    );
    assert_eq!(TextStyle::default().combine_upright, None);
}

#[test]
fn engine_text_orientation_upright_turns_latin_upright_with_vertical_advances() {
    let style = TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        writing_mode: WritingMode::TbRl,
        text_orientation: TextOrientation::Upright,
        ..TextStyle::default()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("abc", 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 1);
    let run = runs[0];
    assert_eq!(run.text.as_deref(), Some("abc"));
    assert_eq!(run.orientation, Orientation::Upright);
    assert_eq!(run.direction, TextDirection::Ttb);
    let advances = run.advances.as_ref().expect("advances");
    assert_eq!(advances.len(), 3);
    for advance in advances {
        assert!((advance - 10.0).abs() < 1e-9, "{advances:?}");
    }
    assert_eq!(
        block
            .style
            .as_ref()
            .and_then(|style| style.text_orientation),
        Some(TextOrientation::Upright)
    );
}

#[test]
fn engine_text_orientation_sideways_rotates_cjk() {
    let style = TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        writing_mode: WritingMode::TbRl,
        text_orientation: TextOrientation::Sideways,
        ..TextStyle::default()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢字", 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].text.as_deref(), Some("漢字"));
    assert_eq!(runs[0].orientation, Orientation::Rotated);
    assert_eq!(runs[0].direction, TextDirection::Ttb);
    let advances = runs[0].advances.as_ref().expect("advances");
    // Rotated glyphs advance by their horizontal width (0.5em fallback).
    for advance in advances {
        assert!((advance - 5.0).abs() < 1e-9, "{advances:?}");
    }
}

#[test]
fn engine_tate_chu_yoko_renders_digits_as_one_upright_cell() {
    let style = TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        writing_mode: WritingMode::TbRl,
        combine_upright: Some(TextCombineUpright::All),
        ..TextStyle::default()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢123字", 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    let texts: Vec<&str> = runs.iter().filter_map(|run| run.text.as_deref()).collect();
    assert_eq!(texts, vec!["漢", "123", "字"]);
    for run in &runs {
        assert_eq!(run.orientation, Orientation::Upright);
        assert_eq!(run.direction, TextDirection::Ttb);
    }
    let digits = runs
        .iter()
        .find(|run| run.text.as_deref() == Some("123"))
        .expect("tcy run");
    let advances = digits.advances.as_ref().expect("advances");
    assert_eq!(advances.len(), 3);
    let total: f64 = advances.iter().sum();
    assert!(
        (total - 10.0).abs() < 1e-9,
        "tate-chu-yoko group must occupy one em cell: {advances:?}"
    );
    let run_style = digits.style.as_ref().expect("style");
    assert_eq!(
        run_style
            .extra
            .get("text_combine_upright")
            .and_then(|value| value.as_str()),
        Some("all")
    );
    assert_eq!(
        block
            .style
            .as_ref()
            .and_then(|style| style.text_combine_upright),
        Some(TextCombineUpright::All)
    );
}
