use arrolio::color::Color;
use arrolio::column_set::ColumnSet;
use arrolio::common::WritingMode;
use arrolio::text_direction::{detect, ltr, neutral, reverse_for_rtl, rtl, DetectedDirection};

#[test]
fn color_parses_hex_rgb_percent_and_named_forms() {
    let short = Color::parse("#f00").unwrap();
    assert!((short.red - 1.0).abs() < 1e-9);
    assert_eq!(short.green, 0.0);
    assert_eq!(short.blue, 0.0);

    let long = Color::parse("#102030").unwrap();
    assert!((long.red - 16.0 / 255.0).abs() < 1e-9);
    assert!((long.green - 32.0 / 255.0).abs() < 1e-9);
    assert!((long.blue - 48.0 / 255.0).abs() < 1e-9);

    let rgb = Color::parse("rgb(255, 0, 128)").unwrap();
    assert!((rgb.red - 1.0).abs() < 1e-9);
    assert!((rgb.blue - 128.0 / 255.0).abs() < 1e-9);

    let pct = Color::parse("rgb(50%, 25%, 0%)").unwrap();
    assert!((pct.red - 0.5).abs() < 1e-9);
    assert!((pct.green - 0.25).abs() < 1e-9);

    let named = Color::parse("Navy").unwrap();
    assert!((named.blue - 128.0 / 255.0).abs() < 1e-9);
    assert_eq!(named.red, 0.0);

    assert!(Color::parse("").is_none());
    assert!(Color::parse("not-a-color").is_none());
    assert!(Color::parse("#12").is_none());

    assert!(Color::parse("#808080").unwrap().grayscale());
    assert!(!named.grayscale());
    assert!((Color::new(1.0, 1.0, 1.0, 1.0).to_grayscale_float() - 1.0).abs() < 1e-9);
}

#[test]
fn text_direction_detects_ltr_rtl_and_mixed() {
    assert_eq!(detect("hello world"), DetectedDirection::Ltr);
    assert_eq!(detect(""), DetectedDirection::Ltr);
    assert_eq!(detect("שלום עולם"), DetectedDirection::Rtl);
    assert!(rtl('ש'));
    assert!(rtl('ع'));
    assert!(!rtl('a'));
    assert!(ltr('a'));
    assert!(!ltr('1'));
    assert!(neutral(' '));
    assert!(neutral('5'));
    assert_eq!(reverse_for_rtl("abc"), "cba");
}

#[test]
fn column_set_splits_width_into_equal_columns() {
    let columns = ColumnSet::new(2, 10.0, 210.0, 100.0);
    assert!((columns.column_width() - 100.0).abs() < 1e-9);
    assert_eq!(columns.column_x(0), 0.0);
    assert_eq!(columns.column_x(1), 110.0);
    assert_eq!(columns.each_column(), vec![(0.0, 100.0), (110.0, 100.0)]);
    assert!(!columns.single_column());

    let single = ColumnSet::new(1, 10.0, 210.0, 100.0);
    assert!(single.single_column());
    assert_eq!(single.column_width(), 210.0);
    assert_eq!(single.column_x(0), 0.0);
}

#[test]
fn writing_mode_reports_directions_and_parses_spellings() {
    assert!(!WritingMode::LrTb.vertical());
    assert!(WritingMode::TbRl.vertical());
    assert!(WritingMode::RlTb.rtl());
    assert!(WritingMode::LrTb.ltr());
    assert_eq!(WritingMode::LrTb.inline_direction(), [1, 0]);
    assert_eq!(WritingMode::RlTb.inline_direction(), [-1, 0]);
    assert_eq!(WritingMode::TbRl.inline_direction(), [0, 1]);
    assert_eq!(WritingMode::LrTb.block_direction(), [0, 1]);
    assert_eq!(WritingMode::TbRl.block_direction(), [-1, 0]);
    assert_eq!(WritingMode::parse("lr-tb"), WritingMode::LrTb);
    assert_eq!(WritingMode::parse("tb_rl"), WritingMode::TbRl);
    assert_eq!(WritingMode::parse("tbrl"), WritingMode::TbRl);
    assert_eq!(WritingMode::parse("wat"), WritingMode::LrTb);
}
