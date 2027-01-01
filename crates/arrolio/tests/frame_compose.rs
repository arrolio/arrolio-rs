//! Frame/story composition tests: thread chains, overset, anchored wrap fixed
//! point, note placement, table splitting/spans and vertical justification.

use arrolio::common::Rect;
use arrolio::error::ModelError;
use arrolio::frame_compose::{
    compose_frame_chain, frame_chain, place_notes, resolve_anchored_wrap, split_table,
    validate_table_spans, vertical_justify, NotePlacementKind, StoryLine, TableFragment,
    WrapObstacle, MIN_WRAP_PASSES,
};
use arrolio::frame_document::{
    Affine, FrameDocument, Page, PageItem, PageMargins, Spread, Story, Table, TableCell, TableRow,
    TableRowType, TextWrap, VerticalJustification, WrapMode, WrapSide,
};

fn bounds(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn frame_item(
    id: &str,
    previous: Option<&str>,
    next: Option<&str>,
    bounds: Rect,
    columns: Option<u32>,
    inset: Option<[f64; 4]>,
) -> PageItem {
    PageItem::TextFrame {
        id: id.to_string(),
        story_id: Some("story".to_string()),
        bounds,
        transform: Affine::identity(),
        previous_frame: previous.map(str::to_string),
        next_frame: next.map(str::to_string),
        columns,
        inset,
        vertical_justification: VerticalJustification::Top,
        first_baseline_offset: 0.0,
        text_wrap: TextWrap::default(),
        frame_grid: None,
        fill_color: None,
        stroke_color: None,
        layer_id: None,
        conditions: Vec::new(),
    }
}

fn document_with_chain(frame2_next: Option<&str>) -> FrameDocument {
    let mut document = FrameDocument::new();
    document.spreads = vec![Spread {
        id: "spread".to_string(),
        name: "Spread".to_string(),
        pages: vec![Page {
            id: "page".to_string(),
            name: "1".to_string(),
            bounds: bounds(0.0, 0.0, 500.0, 800.0),
            margins: PageMargins::default(),
            master_page: None,
        }],
        items: vec![
            frame_item(
                "frame1",
                None,
                Some("frame2"),
                bounds(40.0, 40.0, 250.0, 120.0),
                Some(1),
                Some([5.0, 10.0, 5.0, 10.0]),
            ),
            frame_item(
                "frame2",
                Some("frame1"),
                frame2_next,
                bounds(40.0, 200.0, 250.0, 60.0),
                Some(2),
                None,
            ),
        ],
        parent: None,
    }];
    document.stories = vec![Story {
        id: "story".to_string(),
        paragraphs: Vec::new(),
        notes: Vec::new(),
        anchored_items: Vec::new(),
    }];
    document
}

#[test]
fn frame_chain_follows_thread_links_and_applies_insets() {
    let document = document_with_chain(None);
    let chain = frame_chain(&document, "story").expect("chain resolves");
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0].id, "frame1");
    assert_eq!(chain[0].width, 230.0);
    assert_eq!(chain[0].height, 110.0);
    assert_eq!(chain[0].columns, 1);
    assert_eq!(chain[1].id, "frame2");
    assert_eq!(chain[1].width, 250.0);
    assert_eq!(chain[1].height, 60.0);
    assert_eq!(chain[1].columns, 2);
    assert_eq!(chain[0].next_frame.as_deref(), Some("frame2"));
    assert_eq!(chain[1].previous_frame.as_deref(), Some("frame1"));

    let cyclic = document_with_chain(Some("frame1"));
    assert!(matches!(
        frame_chain(&cyclic, "story"),
        Err(ModelError::Validation(_))
    ));

    let empty = FrameDocument::new();
    assert!(matches!(
        frame_chain(&empty, "story"),
        Err(ModelError::Validation(_))
    ));
}

#[test]
fn frame_chain_composition_reports_overset_and_columns() {
    let document = document_with_chain(None);
    let chain = frame_chain(&document, "story").expect("chain");
    let lines: Vec<StoryLine> = (0..17).map(|_| StoryLine { height: 10.0 }).collect();
    let composition = compose_frame_chain(&chain, &lines).expect("composition");
    assert!(!composition.overset);
    assert_eq!(composition.overset_lines, 0);
    assert_eq!(composition.placements.len(), 3);
    // frame1: 110pt usable height holds 11 lines.
    assert_eq!(
        composition.placements[0],
        arrolio::frame_compose::LinePlacement {
            frame_index: 0,
            column: 0,
            line_start: 0,
            line_end: 11,
            used_height: 110.0,
        }
    );
    // frame2: 2 columns of 30pt each hold 3 lines.
    assert_eq!(composition.placements[1].frame_index, 1);
    assert_eq!(composition.placements[1].column, 0);
    assert_eq!(composition.placements[1].line_start, 11);
    assert_eq!(composition.placements[1].line_end, 14);
    assert_eq!(composition.placements[2].column, 1);
    assert_eq!(composition.placements[2].line_end, 17);

    let more: Vec<StoryLine> = (0..20).map(|_| StoryLine { height: 10.0 }).collect();
    let composition = compose_frame_chain(&chain, &more).expect("composition");
    assert!(composition.overset);
    assert_eq!(composition.overset_lines, 3);

    // A line taller than every column is overset explicitly.
    let tall = vec![StoryLine { height: 120.0 }];
    let composition = compose_frame_chain(&chain, &tall).expect("composition");
    assert_eq!(composition.overset_lines, 1);
    assert!(composition.placements.is_empty());

    // Validation errors.
    assert!(matches!(
        compose_frame_chain(&[], &lines),
        Err(ModelError::Validation(_))
    ));
    let mut bad = chain.clone();
    bad[0].columns = 0;
    assert!(matches!(
        compose_frame_chain(&bad, &lines),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        compose_frame_chain(&chain, &[StoryLine { height: -1.0 }]),
        Err(ModelError::Validation(_))
    ));
}

fn wrap_obstacle(y: f64, height: f64, width: f64) -> WrapObstacle {
    WrapObstacle {
        rect: bounds(0.0, y, width, height),
        wrap: TextWrap {
            mode: WrapMode::BoundingBox,
            side: WrapSide::BothSides,
            offsets: [0.0; 4],
            invert: false,
        },
    }
}

#[test]
fn anchored_wrap_converges_with_fixed_point() {
    let obstacles = vec![wrap_obstacle(12.0, 28.0, 30.0)];
    let layout = resolve_anchored_wrap(100.0, &obstacles, 3, |width| 10.0 + (100.0 - width) * 0.5)
        .expect("wrap converges");
    assert!(layout.converged);
    assert!(layout.passes >= MIN_WRAP_PASSES);
    assert_eq!(layout.line_widths, vec![100.0, 70.0, 70.0]);
    assert_eq!(layout.line_heights, vec![10.0, 25.0, 25.0]);
    assert_eq!(layout.line_tops, vec![0.0, 10.0, 35.0]);

    let no_obstacles = resolve_anchored_wrap(100.0, &[], 2, |_| 12.0).expect("trivial wrap");
    assert_eq!(no_obstacles.line_widths, vec![100.0, 100.0]);
    assert_eq!(no_obstacles.passes, MIN_WRAP_PASSES);
}

#[test]
fn anchored_wrap_reports_non_convergence() {
    let obstacles = vec![wrap_obstacle(5.0, 8.0, 30.0)];
    let error = resolve_anchored_wrap(100.0, &obstacles, 3, |width| {
        if (width - 100.0).abs() < 1e-6 {
            10.0
        } else {
            0.5
        }
    })
    .expect_err("oscillating wrap must fail");
    assert!(matches!(error, ModelError::Validation(_)));
    assert!(error.to_string().contains("did not converge"));

    assert!(matches!(
        resolve_anchored_wrap(0.0, &[], 1, |_| 10.0),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        resolve_anchored_wrap(100.0, &[], 1, |_| f64::NAN),
        Err(ModelError::Validation(_))
    ));
}

#[test]
fn notes_place_per_column_and_span_or_overset() {
    let result = place_notes(&[60.0, 50.0, 30.0, 120.0, 250.0], 100.0, 2, 2).expect("notes");
    assert_eq!(result.placements.len(), 4);
    assert_eq!(
        result.placements[0].kind,
        NotePlacementKind::Column {
            frame_index: 0,
            column: 0,
        }
    );
    assert_eq!(result.placements[1].y, 0.0);
    assert_eq!(
        result.placements[1].kind,
        NotePlacementKind::Column {
            frame_index: 0,
            column: 1,
        }
    );
    assert_eq!(result.placements[2].y, 50.0);
    assert_eq!(
        result.placements[3].kind,
        NotePlacementKind::Span { frame_index: 1 }
    );
    assert_eq!(result.overset, vec![4]);

    assert!(matches!(
        place_notes(&[10.0], 0.0, 2, 1),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        place_notes(&[-1.0], 100.0, 2, 1),
        Err(ModelError::Validation(_))
    ));
}

fn row(row_type: TableRowType, cells: usize) -> TableRow {
    TableRow {
        row_type,
        min_height: None,
        cells: (0..cells)
            .map(|_| TableCell {
                row_span: 1,
                column_span: 1,
                style_id: None,
                paragraphs: Vec::new(),
                fill_color: None,
            })
            .collect(),
    }
}

#[test]
fn tables_split_with_repeated_headers_and_footers() {
    let table = Table {
        id: "table1".to_string(),
        style_id: None,
        column_widths: vec![100.0, 100.0],
        rows: vec![
            row(TableRowType::Header, 2),
            row(TableRowType::Body, 2),
            row(TableRowType::Body, 2),
            row(TableRowType::Body, 2),
            row(TableRowType::Footer, 2),
        ],
    };
    let occupancy = validate_table_spans(&table).expect("spans valid");
    assert_eq!(occupancy.len(), 5);
    assert!(occupancy.iter().all(|row| row == &vec![true, true]));

    let fragments =
        split_table(&table, &[10.0, 20.0, 20.0, 20.0, 8.0], &[60.0, 60.0]).expect("table splits");
    assert_eq!(
        fragments,
        vec![
            TableFragment {
                fragment_index: 0,
                header_rows: vec![0],
                body_rows: vec![1, 2],
                footer_rows: vec![4],
                height: 58.0,
            },
            TableFragment {
                fragment_index: 1,
                header_rows: vec![0],
                body_rows: vec![3],
                footer_rows: vec![4],
                height: 38.0,
            },
        ]
    );

    // A row taller than the frame errors instead of being dropped.
    let error = split_table(&table, &[10.0, 60.0, 20.0, 20.0, 8.0], &[60.0])
        .expect_err("oversized row fails");
    assert!(error.to_string().contains("does not fit"));
    // Header/footer overhead larger than every frame.
    assert!(matches!(
        split_table(&table, &[10.0, 20.0, 20.0, 20.0, 8.0], &[10.0, 10.0]),
        Err(ModelError::Validation(_))
    ));
    // Height count mismatch.
    assert!(matches!(
        split_table(&table, &[10.0], &[100.0]),
        Err(ModelError::Validation(_))
    ));
}

#[test]
fn table_span_validation_rejects_overlaps_and_bounds() {
    let overlapping = Table {
        id: "overlap".to_string(),
        style_id: None,
        column_widths: vec![100.0, 100.0, 100.0],
        rows: vec![
            TableRow {
                row_type: TableRowType::Body,
                min_height: None,
                cells: vec![
                    TableCell {
                        row_span: 1,
                        column_span: 1,
                        style_id: None,
                        paragraphs: Vec::new(),
                        fill_color: None,
                    },
                    TableCell {
                        row_span: 2,
                        column_span: 1,
                        style_id: None,
                        paragraphs: Vec::new(),
                        fill_color: None,
                    },
                    TableCell {
                        row_span: 1,
                        column_span: 1,
                        style_id: None,
                        paragraphs: Vec::new(),
                        fill_color: None,
                    },
                ],
            },
            TableRow {
                row_type: TableRowType::Body,
                min_height: None,
                cells: vec![TableCell {
                    row_span: 1,
                    column_span: 2,
                    style_id: None,
                    paragraphs: Vec::new(),
                    fill_color: None,
                }],
            },
        ],
    };
    assert!(validate_table_spans(&overlapping)
        .expect_err("overlap")
        .to_string()
        .contains("overlapping"));

    let valid = Table {
        id: "span".to_string(),
        style_id: None,
        column_widths: vec![100.0, 100.0, 100.0],
        rows: vec![
            TableRow {
                row_type: TableRowType::Body,
                min_height: None,
                cells: vec![
                    TableCell {
                        row_span: 2,
                        column_span: 2,
                        style_id: None,
                        paragraphs: Vec::new(),
                        fill_color: None,
                    },
                    TableCell {
                        row_span: 1,
                        column_span: 1,
                        style_id: None,
                        paragraphs: Vec::new(),
                        fill_color: None,
                    },
                ],
            },
            TableRow {
                row_type: TableRowType::Body,
                min_height: None,
                cells: vec![TableCell {
                    row_span: 1,
                    column_span: 1,
                    style_id: None,
                    paragraphs: Vec::new(),
                    fill_color: None,
                }],
            },
        ],
    };
    let occupancy = validate_table_spans(&valid).expect("valid spans");
    assert_eq!(occupancy[0], vec![true, true, true]);
    assert_eq!(occupancy[1], vec![true, true, true]);

    let overflow = Table {
        id: "width".to_string(),
        style_id: None,
        column_widths: vec![100.0, 100.0],
        rows: vec![TableRow {
            row_type: TableRowType::Body,
            min_height: None,
            cells: vec![TableCell {
                row_span: 1,
                column_span: 3,
                style_id: None,
                paragraphs: Vec::new(),
                fill_color: None,
            }],
        }],
    };
    assert!(validate_table_spans(&overflow).is_err());
}

#[test]
fn vertical_justification_offsets_and_gaps() {
    let top = vertical_justify(VerticalJustification::Top, 60.0, 100.0, 4).expect("top");
    assert_eq!(top.start_offset, 0.0);
    assert_eq!(top.extra_gap, 0.0);
    let center = vertical_justify(VerticalJustification::Center, 60.0, 100.0, 4).expect("center");
    assert_eq!(center.start_offset, 20.0);
    let bottom = vertical_justify(VerticalJustification::Bottom, 60.0, 100.0, 4).expect("bottom");
    assert_eq!(bottom.start_offset, 40.0);
    let justify =
        vertical_justify(VerticalJustification::Justify, 60.0, 100.0, 4).expect("justify");
    assert!(justify.justified);
    assert!((justify.extra_gap - 40.0 / 3.0).abs() < 1e-9);
    let single = vertical_justify(VerticalJustification::Justify, 60.0, 100.0, 1).expect("single");
    assert!(!single.justified);
    assert_eq!(single.extra_gap, 0.0);
    assert!(matches!(
        vertical_justify(VerticalJustification::Top, 110.0, 100.0, 1),
        Err(ModelError::Validation(_))
    ));
}
