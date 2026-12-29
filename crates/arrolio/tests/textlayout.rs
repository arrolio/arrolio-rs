use arrolio::common::Alignment;
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::textlayout::{
    break_opportunities, greedy_layout, BreakKind, Line, ParagraphRun, PlacedRun,
};

fn times() -> GlyphMeasurer {
    GlyphMeasurer::new("Times-Roman")
}

#[test]
fn break_opportunities_follow_spaces_hyphens_forced_and_end() {
    let runs = vec![ParagraphRun::plain("ab cd-ef\ngh\u{200b}ij", 10.0)];
    let opportunities = break_opportunities(&runs, &times());
    let kinds: Vec<BreakKind> = opportunities.iter().map(|o| o.kind).collect();
    assert_eq!(kinds[0], BreakKind::Start);
    assert_eq!(kinds.last().copied(), Some(BreakKind::End));
    assert_eq!(kinds.iter().filter(|k| **k == BreakKind::Forced).count(), 1);
    assert_eq!(kinds.iter().filter(|k| **k == BreakKind::Soft).count(), 3);
    let forced = opportunities
        .iter()
        .find(|o| o.kind == BreakKind::Forced)
        .unwrap();
    assert_eq!(forced.char_offset, 8);
}

#[test]
fn greedy_layout_breaks_at_measured_widths() {
    let runs = vec![ParagraphRun::plain("aaa bbb ccc", 10.0)];
    let measurer = times();
    let lines = greedy_layout(&runs, &measurer, 35.0, Alignment::Left);
    assert_eq!(lines.len(), 2);
    let first_width = (3.0 * 444.0 + 250.0 + 3.0 * 500.0 + 250.0) / 100.0;
    assert!((lines[0].width - first_width).abs() < 1e-6);
    assert_eq!(lines[0].placed_runs[0].run.text, "aaa bbb ");
    let second_width = 3.0 * 444.0 / 100.0;
    assert!((lines[1].width - second_width).abs() < 1e-6);
    assert_eq!(lines[1].placed_runs[0].run.text, "ccc");
}

#[test]
fn greedy_layout_emits_chunk_widths_and_offsets() {
    let runs = vec![ParagraphRun::plain("aa bb", 10.0)];
    let lines = greedy_layout(&runs, &times(), 100.0, Alignment::Left);
    assert_eq!(lines.len(), 1);
    let placed = &lines[0].placed_runs[0];
    assert_eq!(placed.chunk_widths.len(), 2);
    let first = (2.0 * 444.0 + 250.0) / 100.0;
    assert!((placed.chunk_widths[0] - first).abs() < 1e-6);
    assert_eq!(placed.x_offset, 0.0);
}

#[test]
fn greedy_line_width_measures_mixed_font_runs_with_their_own_fonts() {
    let mut bold = ParagraphRun::plain("bold", 11.0);
    bold.font = Some("Times-Bold".to_string());
    let mut mono = ParagraphRun::plain("monospace", 11.0);
    mono.font = Some("Courier".to_string());
    let runs = vec![
        ParagraphRun::plain("Inline runs: ", 11.0),
        bold,
        ParagraphRun::plain(" and ", 11.0),
        mono,
    ];
    let times_measurer = times();
    let lines = greedy_layout(&runs, &times_measurer, 500.0, Alignment::Left);
    let line = &lines[0];
    let expected = times_measurer.width_of_run("Inline runs: ", 11.0, 0.0, 0.0)
        + GlyphMeasurer::new("Times-Bold").width_of_run("bold", 11.0, 0.0, 0.0)
        + times_measurer.width_of_run(" and ", 11.0, 0.0, 0.0)
        + GlyphMeasurer::new("Courier").width_of_run("monospace", 11.0, 0.0, 0.0);
    assert!((line.width - expected).abs() < 1e-6, "width {}", line.width);
}

#[test]
fn line_alignment_and_justify_stretch() {
    let placed = PlacedRun {
        run: ParagraphRun::plain("a b c", 10.0),
        x_offset: 0.0,
        chunk_widths: Vec::new(),
    };
    let justify = Line {
        placed_runs: vec![placed.clone()],
        width: 30.0,
        max_width: 40.0,
        align: Alignment::Justify,
        ends_paragraph: false,
    };
    assert!(justify.justified());
    assert!((justify.justify_stretch() - 5.0).abs() < 1e-9);
    assert_eq!(justify.x_offset(), 0.0);
    let centered = Line {
        placed_runs: vec![placed.clone()],
        width: 30.0,
        max_width: 40.0,
        align: Alignment::Center,
        ends_paragraph: false,
    };
    assert!((centered.x_offset() - 5.0).abs() < 1e-9);
    let right = Line {
        placed_runs: vec![placed],
        width: 30.0,
        max_width: 40.0,
        align: Alignment::Right,
        ends_paragraph: false,
    };
    assert!((right.x_offset() - 10.0).abs() < 1e-9);
    assert_eq!(right.justify_stretch(), 0.0);
}

#[test]
fn empty_or_tiny_input_matches_ruby_greedy() {
    let measurer = times();
    let empty = greedy_layout(&[], &measurer, 100.0, Alignment::Left);
    assert_eq!(empty.len(), 1);
    assert!(empty[0].empty());
    let single = vec![ParagraphRun::plain("", 10.0)];
    let lines = greedy_layout(&single, &measurer, 100.0, Alignment::Left);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].empty());
}
