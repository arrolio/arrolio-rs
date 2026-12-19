use arrolio::fontmetrics::{standard_metrics, AfmMetrics, GlyphMeasurer};

#[test]
fn times_roman_metrics_match_afm_data() {
    let metrics = standard_metrics("Times-Roman").expect("standard font present");
    assert_eq!(metrics.ascender, 683.0);
    assert_eq!(metrics.descender, -217.0);
    assert_eq!(metrics.cap_height, 662.0);
    assert_eq!(metrics.advance_width(' '), 250.0);
    assert_eq!(metrics.advance_width('A'), 722.0);
    assert_eq!(metrics.advance_width('H'), 722.0);
    let width = metrics.width_of_string("Hello", 11.0);
    assert!((width - 2222.0 * 11.0 / 1000.0).abs() < 1e-9);
}

#[test]
fn glyph_measurer_exposes_ruby_facade_semantics() {
    let measurer = GlyphMeasurer::new("Times-Roman");
    assert!(measurer.available());
    assert_eq!(measurer.advance_width('A', 11.0), 722.0 * 11.0 / 1000.0);
    assert!((measurer.ascender(11.0) - 683.0 * 11.0 / 1000.0).abs() < 1e-9);
    assert!((measurer.descender(11.0) - (-217.0) * 11.0 / 1000.0).abs() < 1e-9);
    assert!((measurer.cap_height(11.0) - 662.0 * 11.0 / 1000.0).abs() < 1e-9);
    let line = measurer.line_height(10.0, 1.2);
    assert!((line - 900.0 * 10.0 / 1000.0 * 1.2).abs() < 1e-9);
}

#[test]
fn width_of_run_applies_character_and_word_spacing() {
    let measurer = GlyphMeasurer::new("Times-Roman");
    let base = measurer.width_of_run("a b", 10.0, 0.0, 0.0);
    assert!((base - (444.0 + 250.0 + 500.0) / 100.0).abs() < 1e-9);
    let spaced = measurer.width_of_run("a b", 10.0, 2.0, 3.0);
    assert!((spaced - (base + 2.0 * 2.0 + 3.0)).abs() < 1e-9);
}

#[test]
fn unknown_fonts_fall_back_to_the_estimate() {
    let measurer = GlyphMeasurer::new("Unknown-Font");
    assert!(!measurer.available());
    assert_eq!(measurer.advance_width('A', 10.0), 5.0);
    assert_eq!(measurer.width_of_string("abc", 10.0), 15.0);
    assert!((measurer.ascender(12.0) - 9.6).abs() < 1e-9);
    assert!((measurer.descender(12.0) + 2.4).abs() < 1e-9);
    assert!((measurer.cap_height(12.0) - 8.4).abs() < 1e-9);
    assert!((measurer.line_height(10.0, 1.5) - 12.0).abs() < 1e-9);
}

#[test]
fn afm_metrics_parse_minimal_source() {
    let metrics = AfmMetrics::parse("Test", "Ascender 700\nDescender -300\nCapHeight 600\nC 65 ; WX 600 ; N A ; B 0 0 0 0 ;\nC -1 ; WX 100 ; N x ;\n");
    assert_eq!(metrics.advance_width('A'), 600.0);
    assert_eq!(metrics.advance_width('B'), 0.0);
    assert_eq!(metrics.ascender(10.0), 7.0);
}
