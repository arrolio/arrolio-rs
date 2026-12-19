//! CJK justification via inter-character spacing (design #13 finding 4.6,
//! issue #21): justified lines without ASCII spaces distribute the
//! underfull slack across their inter-character gaps in horizontal and
//! vertical PSM emission.

use std::collections::BTreeMap;

use arrolio::common::{Alignment, Direction, Length, Size, WritingMode};
use arrolio::engine::{layout_flowables, layout_text};
use arrolio::flowables::{Flowable, LineBreak, TextFlowable, TextStyle};
use arrolio::language::print_psm;
use arrolio::layoutspec::{Margins, PageMaster, PageSize};
use arrolio::psm::{BoxItem, DocumentInfo, LayoutDocument, Run, TextBlock};
use arrolio::textlayout::ParagraphRun;

/// A page master whose body region is exactly `width` x `height` points
/// (72pt margins on every side).
fn master_with_body(width: f64, height: f64) -> PageMaster {
    PageMaster {
        size: PageSize::Custom(Size {
            width: width + 144.0,
            height: height + 144.0,
        }),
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
        title: "CJK justification".to_string(),
        lang: "zh-Hant".to_string(),
        direction: Direction::Ltr,
    }
}

/// Unknown font: 0.5em horizontal advance per character (5pt at 10pt),
/// 1em vertical advance for upright glyphs, 12pt line height.
fn horizontal_style(align: Alignment) -> TextStyle {
    TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        align,
        ..TextStyle::default()
    }
}

fn vertical_style(align: Alignment) -> TextStyle {
    TextStyle {
        writing_mode: WritingMode::TbRl,
        ..horizontal_style(align)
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

fn line_text(line: &arrolio::psm::Line) -> String {
    line.items
        .iter()
        .map(|item| match item {
            Run::TextRun(run) => run.text.as_deref().unwrap_or(""),
            other => panic!("expected text run, got {other:?}"),
        })
        .collect()
}

fn line_advances(line: &arrolio::psm::Line) -> Vec<f64> {
    line.items
        .iter()
        .flat_map(|item| match item {
            Run::TextRun(run) => run.advances.clone().unwrap_or_default(),
            other => panic!("expected text run, got {other:?}"),
        })
        .collect()
}

#[test]
fn horizontal_justified_cjk_distributes_slack_across_character_gaps() {
    let measure = 13.5;
    let style = horizontal_style(Alignment::Justify);
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("你好。世界", 10.0)], style);
    let document = layout_text(
        &master_with_body(measure, 700.0),
        "body",
        &[flowable],
        document_info(),
    );
    let block = body_block(&document);
    let texts: Vec<String> = block.lines.iter().map(line_text).collect();
    assert_eq!(texts, vec!["你好。", "世界"]);

    // The first line fits "你好。" (5 + 5 + compressed 2.5 = 12.5) and
    // leaves 1pt of slack across 2 inter-character gaps (0.5pt each).
    // The line-ending 。 is compressed; the final glyph's advance is not
    // stretched.
    let first = &block.lines[0];
    assert_eq!(first.align, Some(Alignment::Justify));
    assert!((first.size.width - measure).abs() < 1e-6, "{first:?}");
    let advances = line_advances(first);
    assert_eq!(advances.len(), 3, "{advances:?}");
    assert!((advances[0] - 5.5).abs() < 1e-9, "{advances:?}");
    assert!((advances[1] - 5.5).abs() < 1e-9, "{advances:?}");
    assert!((advances[2] - 2.5).abs() < 1e-9, "{advances:?}");
    assert!(
        (advances.iter().sum::<f64>() - measure).abs() < 1e-6,
        "{advances:?}"
    );

    // The paragraph-final line is not stretched.
    let last = &block.lines[1];
    assert!((last.size.width - 10.0).abs() < 1e-6, "{last:?}");
    let last_advances = line_advances(last);
    assert_eq!(last_advances.len(), 2);
    assert!(
        last_advances
            .iter()
            .all(|advance| (advance - 5.0).abs() < 1e-9),
        "{last_advances:?}"
    );
}

#[test]
fn horizontal_justified_cjk_full_width_line_is_not_stretched() {
    let measure = 10.0;
    let style = horizontal_style(Alignment::Justify);
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("你好世界", 10.0)], style);
    let document = layout_text(
        &master_with_body(measure, 700.0),
        "body",
        &[flowable],
        document_info(),
    );
    let block = body_block(&document);
    let texts: Vec<String> = block.lines.iter().map(line_text).collect();
    assert_eq!(texts, vec!["你好", "世界"]);

    // "你好" already fills the 10pt measure exactly: no slack to
    // distribute and no advance changes.
    let first = &block.lines[0];
    assert!((first.size.width - measure).abs() < 1e-6, "{first:?}");
    let advances = line_advances(first);
    assert_eq!(advances.len(), 2);
    assert!(
        advances.iter().all(|advance| (advance - 5.0).abs() < 1e-9),
        "{advances:?}"
    );
}

#[test]
fn justified_cjk_single_character_line_has_no_gaps_to_stretch() {
    let measure = 8.0;
    let style = horizontal_style(Alignment::Justify);
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("你好", 10.0)], style);
    let document = layout_text(
        &master_with_body(measure, 700.0),
        "body",
        &[flowable],
        document_info(),
    );
    let block = body_block(&document);
    let texts: Vec<String> = block.lines.iter().map(line_text).collect();
    assert_eq!(texts, vec!["你", "好"]);

    // A single-character line has no inter-character gap; it stays at its
    // natural width even when underfull.
    let first = &block.lines[0];
    assert!((first.size.width - 5.0).abs() < 1e-6, "{first:?}");
    let advances = line_advances(first);
    assert_eq!(advances.len(), 1);
    assert!((advances[0] - 5.0).abs() < 1e-9, "{advances:?}");
}

#[test]
fn ragged_cjk_lines_are_not_stretched() {
    let measure = 13.5;
    let style = horizontal_style(Alignment::Left);
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("你好。世界", 10.0)], style);
    let document = layout_text(
        &master_with_body(measure, 700.0),
        "body",
        &[flowable],
        document_info(),
    );
    let block = body_block(&document);
    let first = &block.lines[0];
    assert_eq!(line_text(first), "你好。");
    assert!((first.size.width - 12.5).abs() < 1e-6, "{first:?}");
    let advances = line_advances(first);
    assert!((advances[0] - 5.0).abs() < 1e-9, "{advances:?}");
    assert!((advances[1] - 5.0).abs() < 1e-9, "{advances:?}");
    assert!((advances[2] - 2.5).abs() < 1e-9, "{advances:?}");
}

#[test]
fn mixed_cjk_latin_justification_stretches_spaces_not_characters() {
    let measure = 40.0;
    let style = horizontal_style(Alignment::Justify);
    let flowable = TextFlowable::new(
        vec![ParagraphRun::plain("abc 漢字 def 漢字 ghi", 10.0)],
        style,
    );
    let document = layout_text(
        &master_with_body(measure, 700.0),
        "body",
        &[flowable],
        document_info(),
    );
    let block = body_block(&document);
    assert!(block.lines.len() >= 2, "{:?}", block.lines.len());
    let first = &block.lines[0];
    assert_eq!(line_text(first), "abc 漢字 ");
    assert!((first.size.width - measure).abs() < 1e-6, "{first:?}");

    // Natural width 35, slack 5 over the 2 ASCII spaces -> 2.5pt per
    // space; every non-space glyph (Latin or Han) keeps its natural
    // 5pt advance.
    let advances = line_advances(first);
    assert_eq!(advances.len(), 7, "{advances:?}");
    for index in [0, 1, 2, 4, 5] {
        assert!(
            (advances[index] - 5.0).abs() < 1e-9,
            "index {index}: {advances:?}"
        );
    }
    for index in [3, 6] {
        assert!(
            (advances[index] - 7.5).abs() < 1e-9,
            "index {index}: {advances:?}"
        );
    }
    assert!(
        (advances.iter().sum::<f64>() - measure).abs() < 1e-6,
        "{advances:?}"
    );
}

#[test]
fn horizontal_justification_distributes_across_multiple_runs() {
    let measure = 22.0;
    let style = horizontal_style(Alignment::Justify);
    let runs = vec![
        ParagraphRun::plain("你好", 10.0),
        ParagraphRun::plain("世界", 10.0),
        ParagraphRun::plain("你好", 10.0),
    ];
    let flowable = TextFlowable::new(runs, style);
    let document = layout_text(
        &master_with_body(measure, 700.0),
        "body",
        &[flowable],
        document_info(),
    );
    let block = body_block(&document);
    let texts: Vec<String> = block.lines.iter().map(line_text).collect();
    assert_eq!(texts, vec!["你好世界", "你好"]);
    let first = &block.lines[0];
    assert_eq!(first.items.len(), 2, "{:?}", first.items);
    assert!((first.size.width - measure).abs() < 1e-6, "{first:?}");

    // Natural width 20, slack 2 over 3 inter-character gaps -> 2/3 each.
    // All glyphs except the line's final glyph are stretched.
    let stretch = 2.0 / 3.0;
    let stretches = line_advances(first);
    assert_eq!(stretches.len(), 4, "{stretches:?}");
    for index in 0..3 {
        assert!(
            (stretches[index] - (5.0 + stretch)).abs() < 1e-9,
            "index {index}: {stretches:?}"
        );
    }
    assert!(
        (stretches[3] - 5.0).abs() < 1e-9,
        "final glyph must not stretch: {stretches:?}"
    );
    assert!(
        (stretches.iter().sum::<f64>() - measure).abs() < 1e-6,
        "{stretches:?}"
    );

    // The second run's offset accounts for the stretch added to the
    // preceding run's inter-character gaps.
    let Run::TextRun(second) = &first.items[1] else {
        panic!("expected a text run");
    };
    assert_eq!(second.text.as_deref(), Some("世界"));
    let offsets = second.offsets.as_ref().expect("second run offset");
    let expected = 10.0 + 2.0 * stretch;
    assert!((offsets[0].x - expected).abs() < 1e-6, "{offsets:?}");
}

#[test]
fn justified_cjk_paragraph_final_line_is_not_stretched() {
    let measure = 20.0;
    let style = horizontal_style(Alignment::Justify);
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("你好", 10.0)], style);
    let document = layout_text(
        &master_with_body(measure, 700.0),
        "body",
        &[flowable],
        document_info(),
    );
    let block = body_block(&document);
    assert_eq!(block.lines.len(), 1);
    let line = &block.lines[0];
    assert!((line.size.width - 10.0).abs() < 1e-6, "{line:?}");
    let advances = line_advances(line);
    assert_eq!(advances.len(), 2);
    assert!(
        advances.iter().all(|advance| (advance - 5.0).abs() < 1e-9),
        "{advances:?}"
    );
}

#[test]
fn vertical_justified_cjk_column_stretches_along_the_column() {
    let column_length = 27.0;
    let style = vertical_style(Alignment::Justify);
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("你好。世界", 10.0)],
        style,
    ));
    let document = layout_flowables(
        &master_with_body(200.0, column_length),
        "body",
        &[flowable],
        document_info(),
        None,
    );
    let block = body_block(&document);
    let texts: Vec<String> = block.lines.iter().map(line_text).collect();
    assert_eq!(texts, vec!["你好。", "世界"]);

    // Vertical upright advances are 10pt; the column-ending 。 compresses
    // to 5pt so the column is 25pt long. The 2pt slack is distributed
    // across the 2 inter-character gaps (1pt each); the final glyph's
    // advance is not stretched.
    let first = &block.lines[0];
    let advances = line_advances(first);
    assert_eq!(advances.len(), 3, "{advances:?}");
    assert!((advances[0] - 11.0).abs() < 1e-9, "{advances:?}");
    assert!((advances[1] - 11.0).abs() < 1e-9, "{advances:?}");
    assert!((advances[2] - 5.0).abs() < 1e-9, "{advances:?}");
    assert!(
        (advances.iter().sum::<f64>() - column_length).abs() < 1e-6,
        "{advances:?}"
    );

    // The paragraph-final column is not stretched.
    let last = &block.lines[1];
    let last_advances = line_advances(last);
    assert_eq!(last_advances.len(), 2, "{last_advances:?}");
    assert!(
        last_advances
            .iter()
            .all(|advance| (advance - 10.0).abs() < 1e-9),
        "{last_advances:?}"
    );
}

#[test]
fn vertical_justification_distributes_across_upright_and_rotated_runs() {
    let column_length = 30.0;
    let style = vertical_style(Alignment::Justify);
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢abc字", 10.0)],
        style,
    ));
    let document = layout_flowables(
        &master_with_body(200.0, column_length),
        "body",
        &[flowable],
        document_info(),
        None,
    );
    let block = body_block(&document);
    let texts: Vec<String> = block.lines.iter().map(line_text).collect();
    assert_eq!(texts, vec!["漢abc", "字"]);

    // Natural column width: 漢 10 (upright) + abc 15 (rotated 5 each) =
    // 25; slack 5 over 3 inter-character gaps (漢→a, a→b, b→c) = 5/3
    // each. The rotated run's final glyph c is the line's final glyph and
    // stays unstretched.
    let first = &block.lines[0];
    let advances = line_advances(first);
    assert_eq!(advances.len(), 4, "{advances:?}");
    let stretch = 5.0 / 3.0;
    assert!(
        (advances[0] - (10.0 + stretch)).abs() < 1e-9,
        "{advances:?}"
    );
    for index in [1, 2] {
        assert!(
            (advances[index] - (5.0 + stretch)).abs() < 1e-9,
            "index {index}: {advances:?}"
        );
    }
    assert!((advances[3] - 5.0).abs() < 1e-9, "{advances:?}");
    assert!(
        (advances.iter().sum::<f64>() - column_length).abs() < 1e-6,
        "{advances:?}"
    );
    assert_eq!(first.items.len(), 2, "{:?}", first.items);
}

#[test]
fn knuth_plass_justified_cjk_line_stretches_to_the_measure() {
    let measure = 13.5;
    let style = TextStyle {
        line_break: LineBreak::KnuthPlass,
        ..horizontal_style(Alignment::Justify)
    };
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("你好。世界", 10.0)], style);
    let document = layout_text(
        &master_with_body(measure, 700.0),
        "body",
        &[flowable],
        document_info(),
    );
    let block = body_block(&document);
    assert!(block.lines.len() >= 2, "{:?}", block.lines.len());
    let first = &block.lines[0];
    assert!((first.size.width - measure).abs() < 1e-6, "{first:?}");
    let advances = line_advances(first);
    assert!(
        (advances.iter().sum::<f64>() - measure).abs() < 1e-6,
        "{advances:?}"
    );
}

#[test]
fn justified_cjk_emission_is_deterministic() {
    let measure = 13.5;
    let style = horizontal_style(Alignment::Justify);
    let master = master_with_body(measure, 700.0);
    let first = print_psm(&layout_text(
        &master,
        "body",
        &[TextFlowable::new(
            vec![ParagraphRun::plain("你好。世界", 10.0)],
            style.clone(),
        )],
        document_info(),
    ))
    .expect("prints PSM");
    let second = print_psm(&layout_text(
        &master,
        "body",
        &[TextFlowable::new(
            vec![ParagraphRun::plain("你好。世界", 10.0)],
            style,
        )],
        document_info(),
    ))
    .expect("prints PSM");
    assert_eq!(first, second);

    let column_length = 27.0;
    let vertical_master = master_with_body(200.0, column_length);
    let vertical_flowable = || {
        Flowable::Text(TextFlowable::new(
            vec![ParagraphRun::plain("你好。世界", 10.0)],
            vertical_style(Alignment::Justify),
        ))
    };
    let first = print_psm(&layout_flowables(
        &vertical_master,
        "body",
        &[vertical_flowable()],
        document_info(),
        None,
    ))
    .expect("prints PSM");
    let second = print_psm(&layout_flowables(
        &vertical_master,
        "body",
        &[vertical_flowable()],
        document_info(),
        None,
    ))
    .expect("prints PSM");
    assert_eq!(first, second);
}
