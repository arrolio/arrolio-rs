use arrolio::common::{Alignment, WritingMode};
use arrolio::flowables::{LineBreak, TextFlowable, TextStyle};
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::textlayout::knuth_plass::knuth_plass_layout;
use arrolio::textlayout::ParagraphRun;

fn times() -> GlyphMeasurer {
    GlyphMeasurer::new("Times-Roman")
}

fn style(line_break: LineBreak) -> TextStyle {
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
        line_break,
        writing_mode: WritingMode::LrTb,
        text_orientation: Default::default(),
        combine_upright: None,
        text_autospace: false,
        font_kerning: false,
        hyphenate: false,
        hyphenation_lang: None,
    }
}

#[test]
fn short_paragraph_fits_on_one_line() {
    let runs = vec![ParagraphRun::plain("Hello world", 10.0)];
    let measurer = times();
    let lines = knuth_plass_layout(&runs, &measurer, 200.0, Alignment::Left);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].placed_runs.len(), 1);
    assert_eq!(lines[0].placed_runs[0].run.text, "Hello world");
    assert_eq!(lines[0].max_width, 200.0);
    assert_eq!(lines[0].align, Alignment::Left);
    let expected = measurer.width_of_string("Hello world", 10.0);
    assert!((lines[0].width - expected).abs() < 1e-6);
    let chunks = &lines[0].placed_runs[0].chunk_widths;
    assert_eq!(chunks.len(), 2);
    assert!((chunks.iter().sum::<f64>() - expected).abs() < 1e-6);
}

#[test]
fn paragraph_wraps_into_multiple_lines() {
    let runs = vec![ParagraphRun::plain("aaa bbb ccc", 10.0)];
    let measurer = times();
    let lines = knuth_plass_layout(&runs, &measurer, 35.0, Alignment::Left);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].placed_runs.len(), 1);
    assert_eq!(lines[0].placed_runs[0].run.text, "aaa bbb");
    assert_eq!(lines[1].placed_runs[0].run.text, "ccc");
    let first_width = (3.0 * 444.0 + 250.0 + 3.0 * 500.0) / 100.0;
    // The break glue at the end of the previous line belongs to neither
    // line (FOP's BreakingAlgorithm accounts it between the break and the
    // next box), so a continuation line starts with its first box.
    let second_width = (3.0 * 444.0) / 100.0;
    assert!((lines[0].width - first_width).abs() < 1e-6);
    assert!((lines[1].width - second_width).abs() < 1e-6);
    assert!(lines.iter().all(|line| line.max_width == 35.0));
}

#[test]
fn forced_newline_splits_paragraph() {
    let runs = vec![ParagraphRun::plain("aaa\nbbb", 10.0)];
    let lines = knuth_plass_layout(&runs, &times(), 100.0, Alignment::Left);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].placed_runs.len(), 1);
    assert_eq!(lines[0].placed_runs[0].run.text, "aaa");
    assert_eq!(lines[1].placed_runs.len(), 1);
    assert_eq!(lines[1].placed_runs[0].run.text, "bbb");
}

#[test]
fn forced_newline_run_followed_by_space_prefixed_run() {
    let runs = vec![
        ParagraphRun::plain("Bureau International de Métrologie Légale", 10.0),
        ParagraphRun::plain("\n", 10.0),
        ParagraphRun::plain(" 11, rue Turgot — 75009 Paris — France", 10.0),
    ];
    let lines = knuth_plass_layout(&runs, &times(), 300.0, Alignment::Left);
    assert_eq!(lines.len(), 2, "lines: {lines:?}");
    assert_eq!(
        lines[0].placed_runs[0].run.text,
        "Bureau International de Métrologie Légale"
    );
    assert!(lines[1]
        .placed_runs
        .iter()
        .any(|placed| placed.run.text.contains("11, rue Turgot")));
}

#[test]
fn empty_input_lays_out_one_empty_line() {
    let lines = knuth_plass_layout(&[], &times(), 100.0, Alignment::Left);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].empty());
}

#[test]
fn text_flowable_dispatches_to_knuth_plass_when_selected() {
    let runs = vec![ParagraphRun::plain("aaa bbb ccc", 10.0)];
    let measurer = times();
    let flowable = TextFlowable::new(runs.clone(), style(LineBreak::KnuthPlass))
        .with_measurer(measurer.clone());
    let lines = flowable.laid_out(35.0);
    let direct = knuth_plass_layout(&runs, &measurer, 35.0, Alignment::Left);
    assert_eq!(lines, direct);
    assert_eq!(lines[0].placed_runs[0].run.text, "aaa bbb");

    let greedy = TextFlowable::new(runs, style(LineBreak::Greedy)).with_measurer(measurer);
    let greedy_lines = greedy.laid_out(35.0);
    assert_eq!(greedy_lines[0].placed_runs[0].run.text, "aaa bbb ");
    assert_ne!(lines, greedy_lines);
    assert_eq!(TextStyle::default().line_break, LineBreak::Greedy);
}

#[test]
fn forced_newline_address_runs() {
    let texts = [
        "Bureau International de Métrologie Légale",
        "\n",
        " 11, rue Turgot — 75009 Paris — France",
        "\n",
        " Telephone: 33 (0)1 48 78 12 82",
        "\n",
        " Fax: 33 (0)1 42 82 17 27",
        "\n",
        " E-mail:  ",
        "\n",
        " Internet: www.oiml.org",
    ];
    let runs: Vec<ParagraphRun> = texts
        .iter()
        .map(|t| ParagraphRun::plain(*t, 10.0))
        .collect();
    let lines = knuth_plass_layout(&runs, &times(), 400.0, Alignment::Justify);
    assert_eq!(lines.len(), 6, "expected six forced lines");
}
