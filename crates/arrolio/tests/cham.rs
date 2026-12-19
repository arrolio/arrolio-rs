use arrolio::cham::parse_inline_markers;

#[test]
fn strips_markers_and_computes_character_offsets() {
    let parsed = parse_inline_markers("時不利兮{1}騅{/1}不逝。");
    assert_eq!(parsed.stripped_text, "時不利兮騅不逝。");
    assert_eq!(parsed.range(1), Some((4, 5)));
    assert!(parsed.diagnostics.is_empty());
}

#[test]
fn supports_overlapping_and_enclosed_ranges() {
    let parsed = parse_inline_markers("{1}力拔{2}山兮{/1}氣蓋{/2}世。");
    assert_eq!(parsed.stripped_text, "力拔山兮氣蓋世。");
    assert_eq!(parsed.range(1), Some((0, 4)));
    assert_eq!(parsed.range(2), Some((2, 6)));
}

#[test]
fn diagnoses_duplicate_unmatched_and_unclosed_markers() {
    let parsed = parse_inline_markers("{1}a{1}b{/2}{2}c");
    let codes: Vec<&str> = parsed.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes.iter().filter(|c| **c == "ARO-CONTENT-002").count(), 1);
    assert_eq!(codes.iter().filter(|c| **c == "ARO-CONTENT-001").count(), 3);
    assert!(parsed.ranges.is_empty());
}
