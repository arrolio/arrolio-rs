use std::sync::Arc;

use arrolio::common::Alignment;
use arrolio::css;
use arrolio::flowables::TextStyle;
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::hyphenation::{
    hyphenate, hyphenator, register_patterns, Hyphenator, DEFAULT_LEFT_MIN, DEFAULT_RIGHT_MIN,
};
use arrolio::style::{Definition, Loader as StyleLoader};
use arrolio::textlayout::knuth_plass::knuth_plass_layout;
use arrolio::textlayout::{break_opportunities, greedy_layout, BreakKind, ParagraphRun};

const CLASSIC_PATTERNS: &str = "hy3ph\nhe2n\nhena4\n1na\nn2at\n1tio\n2io\no2n";
/// The classic pattern set plus a pattern that breaks `hyphen-ation`:
/// `hen3a` places an odd weight 3 (overriding `n2at`'s even 2) between
/// `phen` and `ation`.
const HYPHENATION_PATTERNS: &str = "hy3ph\nhe2n\nhena4\n1na\nn2at\n1tio\n2io\no2n\nhen3a";

fn times() -> GlyphMeasurer {
    GlyphMeasurer::new("Times-Roman")
}

fn test_hyphenator() -> Arc<Hyphenator> {
    Arc::new(Hyphenator::from_patterns(HYPHENATION_PATTERNS, &[]))
}

fn hyphenated_run(text: &str, font_size: f64) -> ParagraphRun {
    let mut run = ParagraphRun::plain(text, font_size);
    run.hyphenate = true;
    run.hyphenator = Some(test_hyphenator());
    run
}

#[test]
fn liang_patterns_match_tex_hyphenation_points() {
    // The classic pattern set: `hy3ph` gives value 3 (odd) after `hy`;
    // `he2n`+`1na` (max 2), `n2at` (2), `hena4` (max 4 even), `2io` (2)
    // and `o2n` (2) are all even, so only `hy` breaks.
    let classic = Hyphenator::from_patterns(CLASSIC_PATTERNS, &[]);
    assert_eq!(classic.hyphenate("hyphenation"), vec![2]);
    assert_eq!(classic.hyphenate_word("hyphenation"), "hy-phenation");

    // Adding `hen3a` breaks after `hyphen` (overriding `n2at`'s even 2).
    let full = Hyphenator::from_patterns(HYPHENATION_PATTERNS, &[]);
    assert_eq!(full.hyphenate("hyphenation"), vec![2, 6]);
    assert_eq!(full.hyphenate_word("hyphenation"), "hy-phen-ation");
}

#[test]
fn odd_even_weights_and_boundary_markers() {
    let odd = Hyphenator::from_patterns("a1b", &[]);
    assert_eq!(odd.hyphenate("xaby"), vec![2]);
    assert_eq!(odd.hyphenate_word("xaby"), "xa-by");

    let even = Hyphenator::from_patterns("a2b", &[]);
    assert!(even.hyphenate("xaby").is_empty());
    assert_eq!(even.hyphenate_word("xaby"), "xaby");

    // `.` anchors a pattern to the start of the word.
    let start = Hyphenator::from_patterns(".ab1c", &[]);
    assert_eq!(start.hyphenate("abcde"), vec![2]);
    assert_eq!(start.hyphenate_word("abcde"), "ab-cde");
    assert!(start.hyphenate("xabcde").is_empty());

    // A higher even weight suppresses a lower odd weight at the same
    // slot (the larger value of the merged pattern weights wins).
    let suppressed = Hyphenator::from_patterns("a1b\na2b", &[]);
    assert!(suppressed.hyphenate("xabcy").is_empty());
    // An overlapping pattern can also suppress the odd weight.
    let overlapping = Hyphenator::from_patterns("a1b\n.xa2b", &[]);
    assert!(overlapping.hyphenate("xabcy").is_empty());
}

#[test]
fn minima_limit_hyphenation_points() {
    assert_eq!(DEFAULT_LEFT_MIN, 2);
    assert_eq!(DEFAULT_RIGHT_MIN, 2);
    let hyphenator = Hyphenator::from_patterns("a1b", &[]);
    assert_eq!(hyphenator.hyphenate("xaby"), vec![2]);
    assert_eq!(hyphenator.left_min(), 2);
    assert_eq!(hyphenator.right_min(), 2);

    let left = Hyphenator::from_patterns("a1b", &[]).with_left_min(3);
    assert!(left.hyphenate("xaby").is_empty());
    let right = Hyphenator::from_patterns("a1b", &[]).with_right_min(3);
    assert!(right.hyphenate("xaby").is_empty());
    let both = Hyphenator::from_patterns("a1b", &[]).with_minima(1, 1);
    assert_eq!(both.hyphenate("xaby"), vec![2]);
    // Too short for the default minima.
    assert!(hyphenator.hyphenate("ab").is_empty());
}

#[test]
fn exceptions_override_patterns_and_tex_file_parses_comments() {
    let hyphenator = Hyphenator::from_patterns(HYPHENATION_PATTERNS, &["hy-phen-a-tion"]);
    assert_eq!(hyphenator.hyphenate("hyphenation"), vec![2, 6, 7]);
    assert_eq!(hyphenator.hyphenate_word("hyphenation"), "hy-phen-a-tion");

    let from_file = Hyphenator::from_tex_file(
        "% a comment line\n\nhy3ph\nhen3a\n% exception\nhy-phen-a-tion\n",
    );
    assert_eq!(from_file.hyphenate("hyphenation"), vec![2, 6, 7]);
    assert_eq!(from_file.hyphenate_word("hyphenation"), "hy-phen-a-tion");
}

#[test]
fn unknown_non_alphabetic_and_cjk_words_are_not_hyphenated() {
    let hyphenator = test_hyphenator();
    assert!(hyphenator.hyphenate("zzzz").is_empty());
    assert!(hyphenator.hyphenate("").is_empty());
    assert!(hyphenator.hyphenate("hello world").is_empty());
    assert!(hyphenator.hyphenate("hyphenation!").is_empty());
    assert!(hyphenator.hyphenate("你好世界").is_empty());
    // Case-insensitive matching preserves the original spelling in output.
    assert_eq!(hyphenator.hyphenate("Hyphenation"), vec![2, 6]);
    assert_eq!(hyphenator.hyphenate_word("Hyphenation"), "Hy-phen-ation");
}

#[test]
fn global_registry_registers_and_resolves_patterns() {
    let lang = "xhyphtest";
    assert!(hyphenator(lang).is_none());
    assert!(hyphenate(lang, "hyphenation").is_empty());
    register_patterns(lang, "hy3ph\nhen3a");
    let resolved = hyphenator(lang).expect("hyphenator registered");
    assert_eq!(resolved.hyphenate("hyphenation"), vec![2, 6]);
    assert_eq!(hyphenate(lang, "hyphenation"), vec![2, 6]);
    // Primary-subtag fallback resolves region variants.
    assert!(hyphenator("xhyphtest-us").is_some());
}

#[test]
fn style_yaml_and_css_wire_hyphenation_settings() {
    let registry = StyleLoader::load(
        "hyphenated:\n  hyphenate: true\n  hyphenation_lang: en\ncss:\n  hyphens: auto\nshort:\n  hyphenate: false\n",
    )
    .expect("YAML loads");
    let hyphenated = registry.resolve("hyphenated");
    assert!(hyphenated.hyphenate);
    assert_eq!(hyphenated.hyphenation_lang.as_deref(), Some("en"));
    assert!(registry.resolve("css").hyphenate);
    assert!(!registry.resolve("short").hyphenate);
    assert!(!Definition::default().hyphenate);
    assert_eq!(Definition::default().hyphenation_lang, None);
    assert_eq!(Definition::from_map(&hyphenated.to_map()), hyphenated);

    let style = TextStyle::from(&hyphenated);
    assert!(style.hyphenate);
    assert_eq!(style.hyphenation_lang.as_deref(), Some("en"));
    let run = style.run("hyphenation");
    assert!(run.hyphenate);
    assert_eq!(run.hyphenation_lang.as_deref(), Some("en"));
    assert!(run.hyphenator.is_none());
    let plain = ParagraphRun::plain("hyphenation", 10.0);
    assert!(!plain.hyphenate);
    assert_eq!(plain.hyphenation_lang, None);
    assert!(plain.hyphenator.is_none());

    let compiled =
        css::compile("p { hyphens: auto; }\nq { hyphens: manual; }\nr { hyphens: bogus; }");
    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    assert_eq!(styles.get("p").and_then(|s| s.hyphenate), Some(true));
    assert_eq!(styles.get("q").and_then(|s| s.hyphenate), Some(false));
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("hyphens")),
        "invalid hyphens value should be diagnosed: {:?}",
        compiled.diagnostics
    );
}

#[test]
fn greedy_layout_inserts_hyphens_at_hyphenation_breaks() {
    let measurer = times();
    let run = hyphenated_run("hyphenation", 10.0);

    let opportunities = break_opportunities(std::slice::from_ref(&run), &measurer);
    let hyphens: Vec<(usize, f64)> = opportunities
        .iter()
        .filter(|opportunity| opportunity.kind == BreakKind::Hyphen)
        .map(|opportunity| (opportunity.char_offset, opportunity.width_before))
        .collect();
    assert_eq!(hyphens.len(), 2);
    assert_eq!(hyphens[0].0, 2);
    assert_eq!(hyphens[1].0, 6);
    let hy_hyphen = measurer.width_of_string("hy-", 10.0);
    let hyphen_end = measurer.width_of_string("hyphen-", 10.0);
    assert!((hyphens[0].1 - hy_hyphen).abs() < 1e-9, "{hyphens:?}");
    assert!((hyphens[1].1 - hyphen_end).abs() < 1e-9, "{hyphens:?}");

    // Disabled hyphenation offers only the paragraph bounds as breaks.
    let plain = ParagraphRun::plain("hyphenation", 10.0);
    let plain_opportunities = break_opportunities(std::slice::from_ref(&plain), &measurer);
    assert!(plain_opportunities
        .iter()
        .all(|opportunity| opportunity.kind != BreakKind::Hyphen));

    // A measure that fits each hyphenated segment but not the whole word.
    let measure = measurer.width_of_string("phen-", 10.0) + 0.01;
    let lines = greedy_layout(&[run], &measurer, measure, Alignment::Left);
    let texts: Vec<&str> = lines
        .iter()
        .map(|line| line.placed_runs[0].run.text.as_str())
        .collect();
    assert_eq!(texts, vec!["hy-", "phen-", "ation"]);
    for line in &lines {
        assert!(line.width <= measure + 1e-9, "{line:?}");
        let chunk_total: f64 = line.placed_runs[0].chunk_widths.iter().sum();
        assert!((chunk_total - line.width).abs() < 1e-9, "{line:?}");
    }
    assert!(lines[0].width > measurer.width_of_string("hy", 10.0));

    // Without hyphenation the same measure yields one overflowing line.
    let plain_lines = greedy_layout(&[plain], &measurer, measure, Alignment::Left);
    assert_eq!(plain_lines.len(), 1);
    assert_eq!(plain_lines[0].placed_runs[0].run.text, "hyphenation");
    assert!(plain_lines[0].width > measure);

    // Deterministic.
    let repeat = greedy_layout(
        &[hyphenated_run("hyphenation", 10.0)],
        &measurer,
        measure,
        Alignment::Left,
    );
    assert_eq!(repeat, lines);
}

#[test]
fn knuth_plass_layout_inserts_hyphens_at_hyphenation_breaks() {
    let measurer = times();
    let run = hyphenated_run("hyphenation", 10.0);
    let measure = measurer.width_of_string("phen-", 10.0) + 0.01;
    let lines = knuth_plass_layout(
        std::slice::from_ref(&run),
        &measurer,
        measure,
        Alignment::Left,
    );
    let texts: Vec<&str> = lines
        .iter()
        .map(|line| line.placed_runs[0].run.text.as_str())
        .collect();
    assert_eq!(texts, vec!["hy-", "phen-", "ation"]);
    for line in &lines {
        assert!(line.width <= measure + 1e-9, "{line:?}");
    }
    let combined: String = texts.concat();
    assert_eq!(combined, "hy-phen-ation");

    // Without hyphenation Knuth-Plass cannot break the single word.
    let plain = ParagraphRun::plain("hyphenation", 10.0);
    let plain_lines = knuth_plass_layout(&[plain], &measurer, measure, Alignment::Left);
    assert_eq!(plain_lines.len(), 1);
    assert_eq!(plain_lines[0].placed_runs[0].run.text, "hyphenation");
}

#[test]
fn mixed_cjk_and_latin_only_hyphenates_latin_words() {
    let measurer = times();
    let latin = hyphenated_run("hyphenation", 10.0);
    let mut cjk = ParagraphRun::plain("你好世界", 10.0);
    cjk.hyphenate = true;
    cjk.hyphenator = Some(test_hyphenator());
    let opportunities = break_opportunities(&[latin, cjk], &measurer);
    let hyphens: Vec<(usize, usize)> = opportunities
        .iter()
        .filter(|opportunity| opportunity.kind == BreakKind::Hyphen)
        .map(|opportunity| (opportunity.run_index, opportunity.char_offset))
        .collect();
    assert_eq!(hyphens, vec![(0, 2), (0, 6)]);

    // CJK ideographs inside the same run are left untouched.
    let mixed = hyphenated_run("hyphenation你好世界", 10.0);
    let opportunities = break_opportunities(&[mixed], &measurer);
    let hyphens: Vec<usize> = opportunities
        .iter()
        .filter(|opportunity| opportunity.kind == BreakKind::Hyphen)
        .map(|opportunity| opportunity.char_offset)
        .collect();
    assert_eq!(hyphens, vec![2, 6]);
}
