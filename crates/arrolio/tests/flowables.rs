use arrolio::common::{Alignment, WritingMode};
use arrolio::flowables::{
    margin_overlap, HeadingFlowable, LineBreak, ListFlowable, TextFlowable, TextStyle,
    MATH_LINE_FACTOR,
};
use arrolio::textlayout::ParagraphRun;

fn style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_fallbacks: Vec::new(),
        font_size: 10.0,
        line_spacing: 1.2,
        align: Alignment::Left,
        margin_top: 2.0,
        margin_bottom: 3.0,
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

#[test]
fn margin_overlap_is_min_of_adjacent_spaces() {
    assert_eq!(margin_overlap(6.0, 4.0), 4.0);
    assert_eq!(margin_overlap(2.0, 5.0), 2.0);
    assert_eq!(margin_overlap(0.0, 5.0), 0.0);
}

#[test]
fn text_flowable_height_and_emit_match_ruby_math() {
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("aaa bbb ccc", 10.0)], style());
    let line_height = 900.0 * 10.0 / 1000.0 * 1.2;
    assert!((flowable.line_height() - line_height).abs() < 1e-9);
    assert_eq!(flowable.laid_out(35.0).len(), 2);
    let height = 2.0 * line_height + 2.0 + 3.0;
    assert!((flowable.height(35.0) - height).abs() < 1e-9);
    let (block, total) = flowable.emit(50.0, 100.0, 35.0);
    let block = block.expect("emits a block");
    assert!((total - height).abs() < 1e-9);
    assert_eq!(block.x, 50.0);
    assert_eq!(block.y, 98.0 - 2.0 * line_height);
    assert!((block.height - 2.0 * line_height).abs() < 1e-9);
    assert_eq!(block.line_heights.len(), 2);
    assert_eq!(block.width, 35.0);
}

#[test]
fn text_flowable_splits_head_and_tail_runs() {
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("aaa bbb ccc", 10.0)], style());
    let line_height = 900.0 * 10.0 / 1000.0 * 1.2;
    let (head, tail) = flowable.do_split(35.0, 2.0 + line_height + 1.0);
    let head = head.expect("head flowable");
    let tail = tail.expect("tail flowable");
    assert_eq!(head.runs.len(), 1);
    assert_eq!(head.runs[0].text, "aaa bbb ");
    assert_eq!(tail.runs.len(), 1);
    assert_eq!(tail.runs[0].text, "ccc");
}

#[test]
fn split_returns_self_when_it_fits() {
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("aa bb", 10.0)], style());
    let height = flowable.height(100.0);
    let (head, tail) = flowable.split(100.0, height + 1.0);
    assert!(head.is_some());
    assert!(tail.is_none());
    assert!(flowable.splittable());
}

#[test]
fn math_lines_are_promoted_by_the_math_factor() {
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("a ≤ b", 10.0)], style());
    let line_height = 900.0 * 10.0 / 1000.0 * 1.2;
    let height = line_height * MATH_LINE_FACTOR + 2.0 + 3.0;
    assert!((flowable.height(100.0) - height).abs() < 1e-9);
    let (block, _) = flowable.emit(0.0, 50.0, 100.0);
    let block = block.unwrap();
    assert!((block.line_heights[0] - line_height * MATH_LINE_FACTOR).abs() < 1e-9);
}

#[test]
fn heading_number_gap_splits_the_number_and_title_runs() {
    let plain = HeadingFlowable::new("Scope", style()).with_number("1");
    assert_eq!(plain.full_text(), "1 Scope");
    assert_eq!(plain.text().runs.len(), 1);

    let gapped = HeadingFlowable::new("Scope", style())
        .with_number("1")
        .with_number_gap(11.34);
    assert_eq!(gapped.full_text(), "1 Scope");
    let runs = &gapped.text().runs;
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].text, "1");
    assert_eq!(runs[1].text, "\u{200b}\u{200b}");
    assert!(runs[1].character_spacing > 0.0);
    assert_eq!(runs[2].text, "Scope");
}

#[test]
fn list_marker_scale_scales_the_marker_font_size() {
    let list = ListFlowable::new(Vec::<arrolio::flowables::ListItem>::new())
        .with_style(style())
        .with_marker_scale(1.0);
    assert_eq!(list.marker_style().font_size, 10.0);
    let default_list =
        ListFlowable::new(Vec::<arrolio::flowables::ListItem>::new()).with_style(style());
    assert_eq!(default_list.marker_style().font_size, 6.0);
}
