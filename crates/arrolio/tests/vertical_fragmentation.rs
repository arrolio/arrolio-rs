//! Column-based fragmentation of vertical (`tb_rl` / `tb_lr`) text across
//! pages: columns that fit the remaining usable body width are emitted on
//! the current page and the remaining columns continue on fresh pages
//! until every column is emitted, with no text loss and no overlap.

use std::collections::BTreeMap;

use arrolio::canonical::canonical_json;
use arrolio::common::{Direction, Length, Rect, WritingMode};
use arrolio::diagnostics::Severity;
use arrolio::engine::layout_flowables;
use arrolio::flowables::{Flowable, TextFlowable, TextStyle};
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::psm::{
    BoxItem, BreakKind, DocumentInfo, LayoutDocument, Orientation, Run, TextBlock, TextDirection,
};
use arrolio::textlayout::vertical::upright;
use arrolio::textlayout::ParagraphRun;

const LINE_HEIGHT: f64 = 12.0;
const CHAR_ADVANCE: f64 = 10.0;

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

fn body() -> Rect {
    *master().geometry("body").body().expect("body region")
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Vertical fragmentation".to_string(),
        lang: "zh-Hant".to_string(),
        direction: Direction::Ltr,
    }
}

/// A style with deterministic metrics for CJK test strings: an unknown
/// font name measures every character at 0.5em (5pt at 10pt) and upright
/// glyphs advance by the em (10pt at 10pt); line height is 12pt.
fn vertical_style(writing_mode: WritingMode) -> TextStyle {
    TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        writing_mode,
        ..TextStyle::default()
    }
}

fn columns_per_page() -> usize {
    (body().width / LINE_HEIGHT + 1e-9).floor() as usize
}

fn chars_per_column() -> usize {
    (body().height / CHAR_ADVANCE + 1e-9).floor() as usize
}

fn vertical_flowable(text: &str, writing_mode: WritingMode) -> Flowable {
    Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(text.to_string(), 10.0)],
        vertical_style(writing_mode),
    ))
}

fn body_blocks(document: &LayoutDocument) -> Vec<&TextBlock> {
    document
        .pages
        .iter()
        .flat_map(|page| {
            page.regions
                .iter()
                .filter(|region| region.name == "body")
                .flat_map(|region| region.items.iter())
                .filter_map(|item| match item {
                    BoxItem::TextBlock(block) => Some(block),
                    _ => None,
                })
        })
        .collect()
}

fn block_text(block: &TextBlock) -> String {
    block
        .lines
        .iter()
        .flat_map(|line| line.items.iter())
        .filter_map(|item| match item {
            Run::TextRun(run) => run.text.as_deref(),
            _ => None,
        })
        .collect()
}

fn document_text(document: &LayoutDocument) -> String {
    body_blocks(document)
        .iter()
        .map(|block| block_text(block))
        .collect()
}

fn total_columns(chars: usize) -> usize {
    chars.div_ceil(chars_per_column())
}

#[test]
fn long_tb_rl_text_splits_across_three_pages_without_text_loss() {
    let text = "漢".repeat(6000);
    let flowable = Flowable::Text(
        TextFlowable::new(
            vec![ParagraphRun::plain(text.clone(), 10.0)],
            vertical_style(WritingMode::TbRl),
        )
        .with_anchor_id("verse-1"),
    );
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);

    assert_eq!(document.pages.len(), 3);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );

    let blocks = body_blocks(&document);
    assert_eq!(blocks.len(), 3);
    assert_eq!(document_text(&document), text);

    let per_page = columns_per_page();
    let total = total_columns(text.chars().count());
    assert_eq!(total, 87, "test assumes 87 columns of 69 ideographs");
    let expected_counts = [per_page, per_page, total - 2 * per_page];
    assert_eq!(expected_counts, [37, 37, 13]);

    let body = body();
    for (index, block) in blocks.iter().enumerate() {
        assert_eq!(block.id, format!("pg{}-body-b0", index + 1));
        assert_eq!(
            block.lines.len(),
            expected_counts[index],
            "page {}",
            index + 1
        );
        let xs: Vec<f64> = block.lines.iter().map(|line| line.baseline.x).collect();
        assert!(
            xs.windows(2).all(|pair| pair[0] > pair[1]),
            "columns must progress right-to-left: {xs:?}"
        );
        for pair in xs.windows(2) {
            assert!((pair[0] - pair[1] - LINE_HEIGHT).abs() < 1e-6);
        }
        assert!((block.rect.x + block.rect.width - (body.x + body.width)).abs() < 1e-6);
        assert!((block.rect.width - block.lines.len() as f64 * LINE_HEIGHT).abs() < 1e-6);
    }

    // One anchor on the first fragment, covering the text emitted there.
    assert_eq!(document.anchors.len(), 1);
    let anchor = &document.anchors[0];
    assert_eq!(anchor.source.node, "verse-1");
    assert_eq!(anchor.page, 1);
    assert_eq!(anchor.box_id, "pg1-body-b0");
    let first_page_chars = block_text(blocks[0]).chars().count() as u32;
    assert_eq!(anchor.source.offset_range, [0, first_page_chars]);
    assert_eq!(anchor.glyph_range, Some([0, first_page_chars]));

    // The body stream records the block's continuation across all pages.
    let body_stream = &document.streams[0];
    assert_eq!(body_stream.id, "stream-body");
    assert_eq!(body_stream.fragments.len(), 3);
    assert_eq!(body_stream.fragments[0].page, 1);
    assert_eq!(body_stream.fragments[0].item_range, [0, 1]);
    assert_eq!(body_stream.fragments[0].break_kind, BreakKind::Page);
    assert_eq!(body_stream.fragments[0].continuation, None);
    for (index, fragment) in body_stream.fragments[1..].iter().enumerate() {
        assert_eq!(fragment.page, index as u32 + 2);
        assert_eq!(fragment.item_range, [0, 1]);
        assert_eq!(fragment.continuation, Some(true));
    }
    assert_eq!(body_stream.fragments[1].break_kind, BreakKind::Page);
    assert_eq!(body_stream.fragments[2].break_kind, BreakKind::None);
    assert!(document.validate_psm().is_empty());
}

#[test]
fn long_tb_lr_text_splits_columns_left_to_right_across_pages() {
    let text = "漢".repeat(3000);
    let flowable = vertical_flowable(&text, WritingMode::TbLr);
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);

    assert_eq!(document.pages.len(), 2);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );

    let blocks = body_blocks(&document);
    assert_eq!(blocks.len(), 2);
    assert_eq!(document_text(&document), text);

    let per_page = columns_per_page();
    let total = total_columns(text.chars().count());
    assert_eq!(total, 44);
    assert_eq!(blocks[0].lines.len(), per_page);
    assert_eq!(blocks[1].lines.len(), total - per_page);

    let body = body();
    for block in &blocks {
        let xs: Vec<f64> = block.lines.iter().map(|line| line.baseline.x).collect();
        assert!(
            xs.windows(2).all(|pair| pair[0] < pair[1]),
            "columns must progress left-to-right: {xs:?}"
        );
        for pair in xs.windows(2) {
            assert!((pair[1] - pair[0] - LINE_HEIGHT).abs() < 1e-6);
        }
        assert!((block.rect.x - body.x).abs() < 1e-6);
        assert!((block.rect.width - block.lines.len() as f64 * LINE_HEIGHT).abs() < 1e-6);
    }

    let body_stream = &document.streams[0];
    assert_eq!(body_stream.fragments.len(), 2);
    assert_eq!(body_stream.fragments[0].continuation, None);
    assert_eq!(body_stream.fragments[0].break_kind, BreakKind::Page);
    assert_eq!(body_stream.fragments[1].continuation, Some(true));
    assert_eq!(body_stream.fragments[1].break_kind, BreakKind::None);
}

#[test]
fn vertical_text_that_fits_exactly_does_not_split() {
    let per_page = columns_per_page();
    let per_column = chars_per_column();
    let exact = "漢".repeat(per_page * per_column);
    let document = layout_flowables(
        &master(),
        "body",
        &[vertical_flowable(&exact, WritingMode::TbRl)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );
    let blocks = body_blocks(&document);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].lines.len(), per_page);
    assert_eq!(block_text(blocks[0]), exact);
    assert_eq!(document.streams[0].fragments.len(), 1);
    assert_eq!(document.streams[0].fragments[0].continuation, None);
    assert_eq!(document.streams[0].fragments[0].break_kind, BreakKind::None);

    // One character more needs a second column that does not fit: it
    // continues on a fresh second page.
    let overflow = "漢".repeat(per_page * per_column + 1);
    let document = layout_flowables(
        &master(),
        "body",
        &[vertical_flowable(&overflow, WritingMode::TbRl)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 2);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );
    let blocks = body_blocks(&document);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].lines.len(), per_page);
    assert_eq!(blocks[1].lines.len(), 1);
    assert_eq!(document_text(&document), overflow);
}

#[test]
fn horizontal_layout_is_unchanged() {
    let style = TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        ..TextStyle::default()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("word ".repeat(2000), 10.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);

    assert!(document.pages.len() > 1);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );
    let blocks = body_blocks(&document);
    assert_eq!(blocks.len(), document.pages.len());
    let body = body();
    for block in &blocks {
        assert!((block.rect.x - body.x).abs() < 1e-6);
        assert!((block.rect.width - body.width).abs() < 1e-6);
        for line in &block.lines {
            for item in &line.items {
                if let Run::TextRun(run) = item {
                    assert_eq!(run.direction, TextDirection::Ltr);
                    assert_eq!(run.orientation, Orientation::Upright);
                }
            }
        }
    }
    let body_stream = &document.streams[0];
    assert_eq!(body_stream.fragments.len(), document.pages.len());
    assert_eq!(body_stream.fragments[0].continuation, None);
    assert!(body_stream
        .fragments
        .iter()
        .skip(1)
        .all(|fragment| fragment.continuation == Some(true)));
}

#[test]
fn vertical_split_is_deterministic() {
    let emit = || {
        let flowable = vertical_flowable(&"漢".repeat(6000), WritingMode::TbRl);
        layout_flowables(&master(), "body", &[flowable], document_info(), None)
    };
    let first = emit();
    let second = emit();
    assert_eq!(
        canonical_json(&first).expect("first canonicalizes"),
        canonical_json(&second).expect("second canonicalizes")
    );
    assert_eq!(
        serde_json::to_string(&first).expect("first serializes"),
        serde_json::to_string(&second).expect("second serializes")
    );
}

#[test]
fn single_column_taller_than_body_reports_overflow_without_splitting() {
    let style = TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 800.0,
        line_pitch: Some(LINE_HEIGHT),
        writing_mode: WritingMode::TbRl,
        ..TextStyle::default()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("漢", 800.0)],
        style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);

    assert_eq!(document.pages.len(), 1);
    let blocks = body_blocks(&document);
    assert_eq!(blocks.len(), 1);
    assert_eq!(block_text(blocks[0]), "漢");
    let diagnostic = document
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-ENGINE-001")
        .unwrap_or_else(|| panic!("expected ARO-ENGINE-001 in {:?}", document.diagnostics));
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(document.streams[0].fragments.len(), 1);
}

#[test]
fn vertical_block_after_horizontal_content_starts_on_a_fresh_page() {
    let horizontal_style = TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        ..TextStyle::default()
    };
    let horizontal = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("alpha beta", 10.0)],
        horizontal_style,
    ));
    let text = "漢".repeat(3000);
    let vertical = vertical_flowable(&text, WritingMode::TbRl);
    let document = layout_flowables(
        &master(),
        "body",
        &[horizontal, vertical],
        document_info(),
        None,
    );

    assert_eq!(document.pages.len(), 3);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );
    let blocks = body_blocks(&document);
    assert_eq!(blocks.len(), 3);
    assert_eq!(block_text(blocks[0]), "alpha beta");
    let vertical_text: String = [block_text(blocks[1]), block_text(blocks[2])].concat();
    assert_eq!(vertical_text, text);
    assert_eq!(blocks[1].lines.len(), columns_per_page());
    assert_eq!(blocks[2].lines.len(), 44 - columns_per_page());

    let body_stream = &document.streams[0];
    assert_eq!(body_stream.fragments.len(), 3);
    assert_eq!(body_stream.fragments[0].continuation, None);
    assert_eq!(body_stream.fragments[1].continuation, None);
    assert_eq!(body_stream.fragments[2].continuation, Some(true));
    assert_eq!(body_stream.fragments[0].break_kind, BreakKind::Page);
    assert_eq!(body_stream.fragments[1].break_kind, BreakKind::Page);
    assert_eq!(body_stream.fragments[2].break_kind, BreakKind::None);
}

#[test]
fn mixed_vertical_text_split_preserves_text_order_and_orientation() {
    let text = "漢字abc".repeat(1500);
    let document = layout_flowables(
        &master(),
        "body",
        &[vertical_flowable(&text, WritingMode::TbRl)],
        document_info(),
        None,
    );
    assert!(document.pages.len() >= 2);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );
    let blocks = body_blocks(&document);
    assert_eq!(document_text(&document), text);
    // The first page carries the beginning of the text.
    assert!(text.starts_with(&block_text(blocks[0])));
    for block in &blocks {
        let xs: Vec<f64> = block.lines.iter().map(|line| line.baseline.x).collect();
        assert!(xs.windows(2).all(|pair| pair[0] > pair[1]), "{xs:?}");
        for line in &block.lines {
            for item in &line.items {
                let Run::TextRun(run) = item else {
                    panic!("expected a text run, got {item:?}");
                };
                assert_eq!(run.direction, TextDirection::Ttb);
                for character in run.text.as_deref().unwrap_or_default().chars() {
                    assert_eq!(
                        run.orientation == Orientation::Upright,
                        upright(character),
                        "orientation mismatch for {character:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn vertical_block_splits_into_the_remaining_width_after_an_earlier_vertical_block() {
    let first = vertical_flowable("漢字", WritingMode::TbRl);
    let text = "漢".repeat(3000);
    let second = vertical_flowable(&text, WritingMode::TbRl);
    let document = layout_flowables(&master(), "body", &[first, second], document_info(), None);

    assert_eq!(document.pages.len(), 2);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );
    let blocks = body_blocks(&document);
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].id, "pg1-body-b0");
    assert_eq!(blocks[1].id, "pg1-body-b1");
    assert_eq!(blocks[2].id, "pg2-body-b0");
    assert_eq!(block_text(blocks[0]), "漢字");
    assert_eq!(blocks[0].lines.len(), 1);

    let body = body();
    assert!((blocks[0].rect.x + blocks[0].rect.width - (body.x + body.width)).abs() < 1e-6);
    let remaining_columns = ((body.width - LINE_HEIGHT) / LINE_HEIGHT + 1e-9).floor() as usize;
    assert_eq!(remaining_columns, 36);
    assert_eq!(blocks[1].lines.len(), remaining_columns);
    assert_eq!(blocks[2].lines.len(), 44 - remaining_columns);
    assert!(
        (blocks[1].rect.x + blocks[1].rect.width - (body.x + body.width - LINE_HEIGHT)).abs()
            < 1e-6
    );
    assert!((blocks[2].rect.x + blocks[2].rect.width - (body.x + body.width)).abs() < 1e-6);
    assert_eq!(
        format!("{}{}", block_text(blocks[1]), block_text(blocks[2])),
        text
    );

    let body_stream = &document.streams[0];
    assert_eq!(body_stream.fragments.len(), 2);
    assert_eq!(body_stream.fragments[0].item_range, [0, 2]);
    assert_eq!(body_stream.fragments[0].continuation, None);
    assert_eq!(body_stream.fragments[0].break_kind, BreakKind::Page);
    assert_eq!(body_stream.fragments[1].item_range, [0, 1]);
    assert_eq!(body_stream.fragments[1].continuation, Some(true));
    assert_eq!(body_stream.fragments[1].break_kind, BreakKind::None);
}
