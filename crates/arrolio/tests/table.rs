use arrolio::common::{Alignment, Direction, Length, PathOp, WritingMode};
use arrolio::engine::{layout_flowables, Flowable};
use arrolio::flowables::{LineBreak, PlacedBox, PlacedRect, PlacedTextBlock, Spacer, TextStyle};
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::psm::{BoxItem, DocumentInfo, Run, TextBlock};
use arrolio::table::{
    AutoLayout, Grid, SplitPolicy, Table, TableCell, TableFlowable, TableFootnote, TableRow,
    VerticalAlign, MIN_COLUMN_WIDTH,
};
use arrolio::textlayout::ParagraphRun;
use std::collections::BTreeMap;

fn style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_fallbacks: Vec::new(),
        font_size: 10.0,
        line_spacing: 1.2,
        align: Alignment::Left,
        margin_top: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        margin_right: 0.0,
        text_indent: 0.0,
        fill_color: None,
        underline: false,
        overline: false,
        emphasis_dot: false,
        wavy: false,
        side_line: None,
        line_pitch: None,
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

fn cell(text: &str) -> TableCell {
    TableCell::text(text)
}

fn row(cells: Vec<TableCell>) -> TableRow {
    TableRow::new(cells)
}

fn table(header: Vec<TableRow>, body: Vec<TableRow>) -> Table {
    Table::new(header, body)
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
        title: "Test".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn placed_text(block: &PlacedTextBlock) -> String {
    block
        .lines
        .iter()
        .flat_map(|line| line.placed_runs.iter())
        .map(|placed| placed.run.text.as_str())
        .collect()
}

fn emit_text_box(boxes: &[PlacedBox]) -> &PlacedTextBlock {
    boxes
        .iter()
        .find_map(|box_| match box_ {
            PlacedBox::Text(block) => Some(block),
            _ => None,
        })
        .expect("a text box")
}

fn emit_text_boxes(boxes: &[PlacedBox]) -> Vec<&PlacedTextBlock> {
    boxes
        .iter()
        .filter_map(|box_| match box_ {
            PlacedBox::Text(block) => Some(block),
            _ => None,
        })
        .collect()
}

fn emit_rect_boxes(boxes: &[PlacedBox]) -> Vec<&PlacedRect> {
    boxes
        .iter()
        .filter_map(|box_| match box_ {
            PlacedBox::Rect(rect) => Some(rect),
            _ => None,
        })
        .collect()
}

fn psm_text(block: &TextBlock) -> String {
    block
        .lines
        .iter()
        .flat_map(|line| line.items.iter())
        .filter_map(|run| match run {
            Run::TextRun(run) => run.text.as_deref(),
            _ => None,
        })
        .collect()
}

#[test]
fn grid_places_plain_cells_in_document_order() {
    let grid = Grid::build(&table(
        vec![row(vec![cell("a"), cell("b")])],
        vec![row(vec![cell("c"), cell("d")])],
    ));
    assert_eq!(grid.column_count, 2);
    assert_eq!(
        grid.placements
            .iter()
            .map(|placement| placement.column_index)
            .collect::<Vec<_>>(),
        vec![0, 1, 0, 1]
    );
    assert_eq!(
        grid.placements
            .iter()
            .map(|placement| placement.row_index)
            .collect::<Vec<_>>(),
        vec![0, 0, 1, 1]
    );
}

#[test]
fn grid_shifts_cells_past_a_colspan() {
    let grid = Grid::build(&table(
        vec![row(vec![cell("wide").with_colspan(2), cell("tail")])],
        vec![row(vec![cell("a"), cell("b"), cell("c")])],
    ));
    assert_eq!(grid.column_count, 3);
    assert_eq!(grid.placements[0].column_index, 0);
    assert_eq!(grid.placements[1].column_index, 2);
}

#[test]
fn grid_skips_slots_covered_by_a_rowspan() {
    let rows = vec![
        row(vec![
            cell("r1c1"),
            cell("r1c2"),
            cell("r1c3").with_rowspan(2),
            cell("r1c4"),
        ]),
        row(vec![cell("r2c1"), cell("r2c2"), cell("r2c4")]),
    ];
    let grid = Grid::build(&table(vec![], rows));
    assert_eq!(grid.column_count, 4);
    let row2 = grid.placements_starting_in(1);
    assert_eq!(
        row2.iter()
            .map(|placement| placement.column_index)
            .collect::<Vec<_>>(),
        vec![0, 1, 3]
    );
    assert_eq!(
        row2.iter()
            .map(|placement| placement.cell.text_content())
            .collect::<Vec<_>>(),
        vec!["r2c1", "r2c2", "r2c4"]
    );
}

#[test]
fn grid_welds_rowspan_rows_into_atomic_groups() {
    let rows = vec![
        row(vec![cell("a"), cell("span").with_rowspan(3), cell("b")]),
        row(vec![cell("c"), cell("d")]),
        row(vec![cell("e"), cell("f")]),
        row(vec![cell("g"), cell("h")]),
    ];
    let grid = Grid::build(&table(vec![], rows));
    assert_eq!(grid.atomic_row_groups(), vec![vec![0, 1, 2], vec![3]]);
}

#[test]
fn grid_returns_singleton_groups_without_rowspans() {
    let grid = Grid::build(&table(
        vec![],
        vec![row(vec![cell("a")]), row(vec![cell("b")])],
    ));
    assert_eq!(grid.atomic_row_groups(), vec![vec![0], vec![1]]);
}

#[test]
fn split_policy_packs_every_group_when_all_fit() {
    let result = SplitPolicy::new(
        vec![vec![0], vec![1], vec![2]],
        vec![20.0, 20.0, 20.0],
        60.0,
    )
    .call();
    assert_eq!(result.head_groups, vec![vec![0], vec![1], vec![2]]);
    assert!(result.tail_groups.is_empty());
    assert!(!result.whole_move());
}

#[test]
fn split_policy_splits_when_a_group_would_overflow() {
    let result = SplitPolicy::new(
        vec![vec![0], vec![1], vec![2]],
        vec![20.0, 20.0, 20.0],
        45.0,
    )
    .call();
    assert_eq!(result.head_groups, vec![vec![0], vec![1]]);
    assert_eq!(result.tail_groups, vec![vec![2]]);
}

#[test]
fn split_policy_signals_whole_move_when_first_group_does_not_fit() {
    let result = SplitPolicy::new(vec![vec![0], vec![1]], vec![30.0, 10.0], 20.0).call();
    assert!(result.whole_move());
    assert_eq!(result.tail_groups, vec![vec![0], vec![1]]);
}

#[test]
fn split_policy_measures_welded_groups_by_summed_height() {
    let groups = vec![vec![0, 1], vec![2]];
    let heights = vec![10.0, 20.0, 10.0];
    let loose = SplitPolicy::new(groups.clone(), heights.clone(), 40.0).call();
    assert_eq!(loose.head_groups, vec![vec![0, 1], vec![2]]);

    let tight = SplitPolicy::new(groups, heights, 35.0).call();
    assert_eq!(tight.head_groups, vec![vec![0, 1]]);
    assert_eq!(tight.tail_groups, vec![vec![2]]);
}

#[test]
fn split_policy_never_reorders_groups() {
    let result =
        SplitPolicy::new(vec![vec![0], vec![1], vec![2]], vec![5.0, 10.0, 5.0], 10.0).call();
    assert_eq!(result.head_groups, vec![vec![0]]);
    assert_eq!(result.tail_groups, vec![vec![1], vec![2]]);
}

#[test]
fn auto_layout_returns_widths_summing_to_available_width() {
    let table = table(
        vec![row(vec![cell("Class A"), cell("Class B")])],
        vec![row(vec![cell("100 000"), cell("10 000")])],
    );
    let widths = AutoLayout::new(&table, 400.0).compute();
    assert_eq!(widths.len(), 2);
    let sum: f64 = widths.iter().sum();
    assert!((sum - 400.0).abs() < 0.01);
    assert!((widths[0] - 200.0).abs() < 1e-9);
    assert!((widths[1] - 200.0).abs() < 1e-9);
}

#[test]
fn auto_layout_gives_wider_columns_more_space() {
    let table = table(
        vec![row(vec![cell("Very Long Header Text"), cell("X")])],
        vec![],
    );
    let widths = AutoLayout::new(&table, 400.0).compute();
    assert!(widths[0] > widths[1]);
}

#[test]
fn auto_layout_respects_minimum_column_width() {
    let table = table(vec![row(vec![cell(""), cell("")])], vec![]);
    let widths = AutoLayout::new(&table, 100.0).compute();
    assert_eq!(widths.len(), 2);
    assert!(widths.iter().all(|width| *width >= MIN_COLUMN_WIDTH));
    assert!((widths.iter().sum::<f64>() - 100.0).abs() < 1e-9);
}

#[test]
fn auto_layout_scales_down_and_distributes_colspan_width() {
    let wide = table(
        vec![row(vec![
            cell("Extremely Long Header Text That Cannot Fit"),
            cell("Another Very Long Header"),
        ])],
        vec![],
    );
    let widths = AutoLayout::new(&wide, 100.0).compute();
    assert_eq!(widths.len(), 2);
    assert!((widths.iter().sum::<f64>() - 100.0).abs() < 1.0);

    let colspan_table = table(
        vec![row(vec![cell("Wide Header").with_colspan(4)])],
        vec![row(vec![cell("A"), cell("B"), cell("C"), cell("D")])],
    );
    let widths = AutoLayout::new(&colspan_table, 400.0).compute();
    assert_eq!(widths.len(), 4);
    assert!(widths.iter().all(|width| *width >= MIN_COLUMN_WIDTH));
    assert!((widths.iter().sum::<f64>() - 400.0).abs() < 0.01);
}

#[test]
fn table_flowable_height_and_row_min_height() {
    let base = TableFlowable::new(table(
        vec![row(vec![cell("H")])],
        vec![row(vec![cell("x")])],
    ))
    .with_style(style())
    .with_min_row_height(20.0);
    assert!((base.height(200.0) - 40.0).abs() < 1e-9);

    let tall_row = TableFlowable::new(table(
        vec![],
        vec![row(vec![cell("x")]).with_min_height(100.0)],
    ))
    .with_style(style());
    assert!(tall_row.height(400.0) >= 100.0);
    assert!((tall_row.height(400.0) - 100.0).abs() < 1e-9);
}

#[test]
fn table_flowable_header_cells_use_bold_style() {
    let flowable = TableFlowable::new(table(
        vec![row(vec![cell("H")])],
        vec![row(vec![cell("x")])],
    ))
    .with_style(style());
    let body_style = flowable.cell_style(false);
    assert_eq!(body_style.font_name, "Times-Roman");
    assert_eq!(body_style.font_size, 10.0);
    let header_style = flowable.cell_style(true);
    assert_eq!(header_style.font_name, "Times-Roman Bold");
    assert_eq!(header_style.font_size, 10.0);

    let boxes = flowable.emit(100.0, 500.0, 200.0).0;
    let texts = emit_text_boxes(&boxes);
    assert_eq!(placed_text(texts[0]), "H");
    assert_eq!(
        texts[0].lines[0].placed_runs[0].run.font.as_deref(),
        Some("Times-Roman Bold")
    );
    assert_eq!(placed_text(texts[1]), "x");
    assert_eq!(
        texts[1].lines[0].placed_runs[0].run.font.as_deref(),
        Some("Times-Roman")
    );
}

#[test]
fn table_flowable_valign_places_cell_text() {
    let expected_y = |valign: Option<VerticalAlign>| -> f64 {
        let mut cell = cell("x");
        cell.valign = valign;
        let flowable = TableFlowable::new(table(vec![], vec![row(vec![cell])]))
            .with_style(style())
            .with_min_row_height(20.0);
        let (boxes, _) = flowable.emit(100.0, 500.0, 200.0);
        emit_text_box(&boxes).y
    };
    // Row 20pt tall at y=500 → bottom 480, cell padding 2, text 10.8pt.
    // Slack = 20 - 10.8 - 4 = 5.2.
    let top = expected_y(Some(VerticalAlign::Top));
    let middle = expected_y(Some(VerticalAlign::Middle));
    let bottom = expected_y(Some(VerticalAlign::Bottom));
    assert!((top - 487.2).abs() < 1e-9);
    assert!((middle - 484.6).abs() < 1e-9);
    assert!((bottom - 482.0).abs() < 1e-9);
    assert!(top > middle && middle > bottom);
    assert!((expected_y(None) - top).abs() < 1e-9);
}

#[test]
fn table_flowable_emit_produces_text_and_rect_boxes() {
    let flowable = TableFlowable::new(table(
        vec![row(vec![cell("H"), cell("B")])],
        vec![row(vec![cell("a"), cell("b")])],
    ))
    .with_style(style())
    .with_min_row_height(20.0);
    let (boxes, consumed) = flowable.emit(100.0, 500.0, 200.0);
    assert!((consumed - 40.0).abs() < 1e-9);
    assert_eq!(boxes.len(), 8);
    assert_eq!(emit_text_boxes(&boxes).len(), 4);
    let rects = emit_rect_boxes(&boxes);
    assert_eq!(rects.len(), 4);

    // Placement order: header left, header right, body left, body right.
    assert_eq!(rects[0].x, 100.0);
    assert_eq!(rects[0].y, 480.0);
    assert_eq!(rects[0].width, 200.0 / 2.0);
    assert_eq!(rects[0].height, 20.0);
    assert_eq!(rects[0].stroke_width, 0.7);
    assert_eq!(rects[1].stroke_width, 0.7);
    assert_eq!(rects[2].stroke_width, 0.5);
    assert_eq!(rects[3].stroke_width, 0.5);
    for rect in &rects {
        assert_eq!(rect.stroke_color.as_deref(), Some("black"));
        assert!(rect.fill_color.is_none());
    }
    assert_eq!(rects[2].y, 460.0);
    assert!((rects[1].x - 200.0).abs() < 1e-9);
}

#[test]
fn table_flowable_rowspan_draws_spanning_cell_once() {
    let flowable = TableFlowable::new(table(
        vec![row(vec![cell("H1"), cell("H2")])],
        vec![
            row(vec![cell("a"), cell("span").with_rowspan(2)]),
            row(vec![cell("b")]),
        ],
    ))
    .with_style(style())
    .with_min_row_height(20.0);
    let (boxes, _) = flowable.emit(100.0, 500.0, 200.0);
    let rects = emit_rect_boxes(&boxes);
    assert_eq!(rects.len(), 5);
    let span = rects
        .iter()
        .max_by(|a, b| a.height.total_cmp(&b.height))
        .expect("spanning rect");
    assert!(span.height >= 40.0);
    assert!(span.y < 500.0 - 20.0 - 20.0);
}

#[test]
fn table_flowable_rowspan_deficit_pushes_into_spanned_rows() {
    let long = cell(&"word ".repeat(30)).with_rowspan(2);
    let flowable = TableFlowable::new(table(
        vec![],
        vec![row(vec![cell("a"), long]), row(vec![cell("b")])],
    ))
    .with_style(style());
    assert!(flowable.height(120.0) > 40.0);
}

#[test]
fn table_flowable_footnote_renders_below_last_row() {
    let footnote = TableFootnote::from_text("a", "note body");
    let flowable = TableFlowable::new(
        table(vec![row(vec![cell("H")])], vec![row(vec![cell("x")])])
            .with_footnotes(vec![footnote.clone()]),
    )
    .with_style(style())
    .with_min_row_height(20.0);
    let (boxes, consumed) = flowable.emit(100.0, 500.0, 200.0);
    let text: String = emit_text_boxes(&boxes)
        .iter()
        .map(|block| placed_text(block))
        .collect();
    assert!(text.contains("a note body"));
    assert!(consumed > 40.0);
    let lowest = emit_text_boxes(&boxes)
        .into_iter()
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .expect("footnote box");
    assert!(lowest.y < 500.0 - 20.0);

    let base = TableFlowable::new(table(
        vec![row(vec![cell("H")])],
        vec![row(vec![cell("x")])],
    ))
    .with_style(style())
    .with_min_row_height(20.0);
    let with_footnote = TableFlowable::new(
        table(vec![row(vec![cell("H")])], vec![row(vec![cell("x")])])
            .with_footnotes(vec![footnote]),
    )
    .with_style(style())
    .with_min_row_height(20.0);
    assert!(with_footnote.height(200.0) - base.height(200.0) > 10.0);
}

#[test]
fn table_flowable_caption_and_continued_caption() {
    let make = || {
        TableFlowable::new(table(
            vec![row(vec![cell("H")])],
            vec![row(vec![cell("x")])],
        ))
        .with_style(style())
        .with_caption_text("Table 9 \u{2014} Title")
        .with_min_row_height(20.0)
    };
    let flowable = make();
    assert_eq!(
        flowable.caption_text.as_deref(),
        Some("Table 9 \u{2014} Title")
    );
    assert_eq!(flowable.short_caption_text(), "Table 9");
    let (boxes, consumed) = flowable.emit(100.0, 500.0, 200.0);
    let caption = emit_text_boxes(&boxes)
        .into_iter()
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .expect("caption box");
    assert_eq!(placed_text(caption), "Table 9 \u{2014} Title");
    assert!(consumed > 40.0);

    let continued = make().with_continued(true);
    let (boxes, _) = continued.emit(100.0, 500.0, 200.0);
    let caption = emit_text_boxes(&boxes)
        .into_iter()
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .expect("caption box");
    assert_eq!(placed_text(caption), "Table 9 (continued)");

    let runs = TableFlowable::new(table(
        vec![row(vec![cell("H")])],
        vec![row(vec![cell("x")])],
    ))
    .with_style(style())
    .with_caption_runs(vec![ParagraphRun::plain("Table 7 \u{2014} Runs", 10.0)]);
    assert_eq!(runs.caption_text.as_deref(), Some("Table 7 \u{2014} Runs"));
    let (boxes, _) = runs.emit(100.0, 500.0, 200.0);
    let caption = emit_text_boxes(&boxes)
        .into_iter()
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .expect("caption box");
    assert_eq!(placed_text(caption), "Table 7 \u{2014} Runs");

    let no_dash = flowable.with_caption_text("Table 9");
    assert_eq!(no_dash.short_caption_text(), "Table 9");
}

#[test]
fn table_flowable_do_split_keeps_welded_rows_together() {
    let mut body: Vec<TableRow> = (1..=8).map(|i| row(vec![cell(&format!("r{i}"))])).collect();
    body[0] = row(vec![cell("r1a"), cell("r1b").with_rowspan(2)]);
    body[1] = row(vec![cell("r2a")]);
    let flowable = TableFlowable::new(table(vec![row(vec![cell("H")])], body))
        .with_style(style())
        .with_min_row_height(25.0);
    let (head, tail) = flowable.do_split(200.0, 105.0);
    let head = head.expect("head");
    let tail = tail.expect("tail");
    assert_eq!(head.table.body.len(), 3);
    assert_eq!(tail.table.body.len(), 5);
}

#[test]
fn table_flowable_do_split_returns_no_head_when_first_group_overflows() {
    let mut body = vec![row(vec![cell("r1a"), cell("r1b").with_rowspan(4)])];
    for i in 2..=4 {
        body.push(row(vec![cell(&format!("r{i}"))]));
    }
    let flowable = TableFlowable::new(table(vec![row(vec![cell("H")])], body))
        .with_style(style())
        .with_min_row_height(25.0);
    let (head, tail) = flowable.do_split(200.0, 60.0);
    assert!(head.is_none());
    let tail = tail.expect("tail");
    assert_eq!(tail.table.body.len(), 4);
    assert!(!tail.continued);
}

#[test]
fn table_flowable_do_split_carries_footnotes_with_tail() {
    let footnote = TableFootnote::from_text("a", "body");
    let body: Vec<TableRow> = (1..=8).map(|i| row(vec![cell(&format!("r{i}"))])).collect();
    let flowable = TableFlowable::new(
        table(vec![row(vec![cell("H")])], body).with_footnotes(vec![footnote.clone()]),
    )
    .with_style(style())
    .with_min_row_height(25.0);
    let (head, tail) = flowable.do_split(200.0, 105.0);
    let head = head.expect("head");
    let tail = tail.expect("tail");
    assert!(head.table.footnotes.is_empty());
    assert_eq!(tail.table.footnotes, vec![footnote]);
    assert!(tail.continued);
}

#[test]
fn table_flowable_do_split_propagates_continued_and_caption() {
    let body: Vec<TableRow> = (0..20).map(|i| row(vec![cell(&format!("r{i}"))])).collect();
    let flowable = TableFlowable::new(table(vec![row(vec![cell("H")])], body))
        .with_style(style())
        .with_caption_text("Table 1");
    let (head, tail) = flowable.do_split(400.0, 50.0);
    let head = head.expect("head");
    let tail = tail.expect("tail");
    assert!(!head.continued);
    assert!(tail.continued);
    assert_eq!(tail.caption_text.as_deref(), Some("Table 1"));
    assert_eq!(head.caption_text.as_deref(), Some("Table 1"));
}

#[test]
fn table_flowable_min_keep_height_covers_caption_header_and_first_group() {
    let rows = vec![
        row(vec![cell("r0")]),
        row(vec![cell("r1")]),
        row(vec![cell("r2")]),
    ];
    let flowable = TableFlowable::new(table(vec![row(vec![cell("H")])], rows.clone()))
        .with_style(style())
        .with_min_row_height(20.0);
    assert!((flowable.min_keep_height(200.0) - 40.0).abs() < 1e-9);

    let with_caption = flowable.clone().with_caption_text("Table 9 \u{2014} Title");
    let caption_height = with_caption.caption_height(200.0);
    assert!((with_caption.min_keep_height(200.0) - (caption_height + 40.0)).abs() < 1e-9);

    let welded_body = vec![
        row(vec![cell("r0"), cell("span").with_rowspan(2)]),
        row(vec![cell("r1")]),
        row(vec![cell("r2")]),
    ];
    let welded = TableFlowable::new(table(vec![row(vec![cell("H")])], welded_body))
        .with_style(style())
        .with_min_row_height(20.0);
    assert!((welded.min_keep_height(200.0) - 60.0).abs() < 1e-9);
}

#[test]
fn table_flowable_column_widths_are_cached() {
    let flowable = TableFlowable::new(table(
        vec![row(vec![cell("Class A"), cell("Class B")])],
        vec![row(vec![cell("100 000"), cell("10 000")])],
    ))
    .with_style(style());
    let first = flowable.column_widths_for(400.0);
    assert_eq!(first.len(), 2);
    assert!((first.iter().sum::<f64>() - 400.0).abs() < 0.01);
    let second = flowable.column_widths_for(100.0);
    assert_eq!(first, second);
}

#[test]
fn engine_lays_out_table_across_pages_with_repeated_header() {
    let body: Vec<TableRow> = (0..30).map(|i| row(vec![cell(&format!("r{i}"))])).collect();
    let flowable = TableFlowable::new(table(vec![row(vec![cell("H")])], body))
        .with_style(style())
        .with_min_row_height(25.0);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Table(flowable)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 2);
    let page1 = &document.pages[0].regions[0];
    let page2 = &document.pages[1].regions[0];
    assert_eq!(page1.items.len(), 54);
    assert_eq!(page2.items.len(), 10);

    let page1_texts: Vec<String> = page1
        .items
        .iter()
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(psm_text(block)),
            _ => None,
        })
        .collect();
    assert_eq!(page1_texts[0], "H");
    assert!(page1_texts.iter().any(|text| text == "r25"));
    assert!(!page1_texts.iter().any(|text| text == "r26"));

    let page2_texts: Vec<String> = page2
        .items
        .iter()
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(psm_text(block)),
            _ => None,
        })
        .collect();
    assert_eq!(page2_texts[0], "H");
    assert_eq!(page2_texts.last().map(String::as_str), Some("r29"));

    // Cell borders become rect path boxes: M/L/L/L/Z with a stroke style.
    match &page1.items[1] {
        BoxItem::Path(path) => {
            assert_eq!(path.path.len(), 5);
            assert_eq!(path.path[0].op, PathOp::M);
            assert_eq!(path.path[0].points, Some(vec![[72.0, 72.0]]));
            assert_eq!(path.path[4].op, PathOp::Z);
            assert_eq!(path.path[4].points, None);
            let rect = path.rect.expect("path rect");
            let geometry = master().geometry("body");
            let body = *geometry.body().expect("body region");
            let page_height = geometry.media_box.height;
            assert!((rect.x - body.x).abs() < 1e-9);
            assert!((rect.y - (page_height - (body.y + body.height))).abs() < 1e-9);
            assert!((rect.height - 25.0).abs() < 1e-9);
            let path_style = path.style.as_ref().expect("path style");
            assert_eq!(
                path_style
                    .extra
                    .get("stroke_color")
                    .and_then(|value| value.as_str()),
                Some("black")
            );
            assert_eq!(
                path_style
                    .extra
                    .get("stroke_width")
                    .and_then(|value| value.as_f64()),
                Some(0.7)
            );
        }
        other => panic!("expected a path box, got {other:?}"),
    }
    // Paths have no structure node; text blocks each contribute one.
    assert_eq!(document.structure.children.len(), 32);
}

#[test]
fn engine_moves_whole_table_when_first_group_does_not_fit() {
    let body = *master().geometry("body").body().expect("body region");
    let flowable = TableFlowable::new(table(
        vec![row(vec![cell("H")])],
        vec![row(vec![cell("r1")]), row(vec![cell("r2")])],
    ))
    .with_style(style())
    .with_min_row_height(25.0);
    let spacer = Spacer::new(body.height - 30.0);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Spacer(spacer), Flowable::Table(flowable)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 2);
    assert!(document.pages[0].regions[0].items.is_empty());
    let items = &document.pages[1].regions[0].items;
    assert_eq!(items.len(), 6);
    let texts: Vec<String> = items
        .iter()
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(psm_text(block)),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["H", "r1", "r2"]);
}
