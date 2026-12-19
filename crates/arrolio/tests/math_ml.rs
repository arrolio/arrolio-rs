use arrolio::math_ml::{extract_from_xml, BaselineShift, InlineRun, InlineRunExtractor};

const MATHML_NS: &str = "http://www.w3.org/1998/Math/MathML";

fn xml(body: &str) -> String {
    format!(r#"<math xmlns="{MATHML_NS}">{body}</math>"#)
}

fn extract(body: &str) -> Vec<InlineRun> {
    InlineRunExtractor::new("inline").extract_from_xml(&xml(body))
}

fn joined(runs: &[InlineRun]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

#[test]
fn extracts_subscripted_identifier_as_base_plus_shifted_scaled_run() {
    let runs = extract("<msub><mi>n</mi><mtext>LC</mtext></msub>");
    assert!(joined(&runs).contains('n'));
    assert!(joined(&runs).contains("LC"));

    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].text, "n");
    assert_eq!(runs[0].style_id, "math_identifier");
    assert_eq!(runs[0].baseline_shift, BaselineShift::Normal);
    assert_eq!(runs[0].font_size_scale, 1.0);

    let sub = runs
        .iter()
        .find(|run| run.text.contains("LC"))
        .expect("subscript run");
    assert_eq!(sub.baseline_shift, BaselineShift::Sub);
    assert_eq!(sub.style_id, "inline");
    assert!(sub.font_size_scale < 1.0);
    assert_eq!(sub.font_size_scale, 0.7);
    assert!(sub.subscript());
    assert!(!sub.superscript());
}

#[test]
fn keeps_relational_operators_as_text() {
    let runs = extract("<mi>p</mi><mo>\u{2264}</mo><mn>0.8</mn>");
    let text = joined(&runs);
    assert!(text.contains('p'));
    assert!(text.contains('\u{2264}'));
    assert!(text.contains("0.8"));
    assert_eq!(text, "p\u{2264}0.8");
    assert_eq!(runs[1].style_id, "inline");
}

#[test]
fn extracts_unit_mtext_content() {
    let runs = extract("<mi>2</mi><mtext>\u{00b0}C</mtext>");
    assert!(joined(&runs).contains('2'));
    assert!(joined(&runs).contains("\u{00b0}C"));
    assert_eq!(runs[0].text, "2");
    assert_eq!(runs[0].style_id, "math_identifier");
    assert_eq!(runs[1].text, "\u{00b0}C");
    assert_eq!(runs[1].style_id, "inline");
}

#[test]
fn marks_identifiers_with_the_math_identifier_style() {
    let runs = extract("<mi>n</mi>");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].text, "n");
    assert_eq!(runs[0].style_id, "math_identifier");
}

#[test]
fn returns_empty_for_unparseable_or_empty_input() {
    let extractor = InlineRunExtractor::new("inline");
    assert_eq!(
        extractor.extract_from_xml("<not-math"),
        Vec::<InlineRun>::new()
    );
    assert_eq!(extractor.extract_from_xml(""), Vec::<InlineRun>::new());
    assert_eq!(
        extract_from_xml("<not-math", "inline"),
        Vec::<InlineRun>::new()
    );
    assert_eq!(extract_from_xml("", "inline"), Vec::<InlineRun>::new());
    assert!(extract_from_xml("   ", "inline").is_empty());
}

#[test]
fn emits_runs_in_document_order() {
    let runs = extract("<mi>a</mi><mi>b</mi><mi>c</mi>");
    assert_eq!(joined(&runs), "abc");
}

#[test]
fn emits_complex_formula_in_document_order() {
    let runs = extract(
        "<mrow><mi>a</mi><msub><mi>b</mi><mn>1</mn></msub><mfrac><mn>2</mn><mn>3</mn></mfrac></mrow>",
    );
    let texts: Vec<&str> = runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(texts, vec!["a", "b", "1", "2", "/", "3"]);
}

#[test]
fn extracts_msub_msup_mover_and_munder_scripts() {
    let sub = extract("<msub><mi>n</mi><mi>i</mi></msub>");
    assert_eq!(joined(&sub), "ni");
    assert_eq!(sub[0].baseline_shift, BaselineShift::Normal);
    assert_eq!(sub[0].font_size_scale, 1.0);
    assert_eq!(sub[1].baseline_shift, BaselineShift::Sub);
    assert_eq!(sub[1].font_size_scale, 0.7);

    let sup = extract("<msup><mi>x</mi><mn>2</mn></msup>");
    assert_eq!(joined(&sup), "x2");
    assert_eq!(sup.len(), 2);
    assert_eq!(sup[0].style_id, "math_identifier");
    assert_eq!(sup[0].baseline_shift, BaselineShift::Normal);
    assert_eq!(sup[0].font_size_scale, 1.0);
    assert_eq!(sup[1].style_id, "inline");
    assert_eq!(sup[1].baseline_shift, BaselineShift::Sup);
    assert_eq!(sup[1].font_size_scale, 0.7);
    assert!(sup[1].superscript());

    let over = extract("<mover><mi>v</mi><mo>-</mo></mover>");
    assert_eq!(joined(&over), "v-");
    assert_eq!(over[0].baseline_shift, BaselineShift::Normal);
    assert_eq!(over[1].baseline_shift, BaselineShift::Sup);
    assert_eq!(over[1].font_size_scale, 0.7);
    assert_eq!(over[1].style_id, "inline");

    let under = extract("<munder><mi>lim</mi><mn>0</mn></munder>");
    assert_eq!(joined(&under), "lim0");
    assert_eq!(under[0].baseline_shift, BaselineShift::Normal);
    assert_eq!(under[0].style_id, "math_identifier");
    assert_eq!(under[1].baseline_shift, BaselineShift::Sub);
    assert_eq!(under[1].font_size_scale, 0.7);
    assert_eq!(under[1].style_id, "inline");
}

#[test]
fn extracts_msupsub_and_munderover_base_sub_sup() {
    let runs = extract("<msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup>");
    assert_eq!(joined(&runs), "xi2");
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].baseline_shift, BaselineShift::Normal);
    assert_eq!(runs[0].font_size_scale, 1.0);
    assert_eq!(runs[1].baseline_shift, BaselineShift::Sub);
    assert_eq!(runs[1].font_size_scale, 0.7);
    assert_eq!(runs[2].baseline_shift, BaselineShift::Sup);
    assert_eq!(runs[2].font_size_scale, 0.7);
    assert_eq!(runs[0].style_id, "math_identifier");
    assert_eq!(runs[1].style_id, "math_identifier");
    assert_eq!(runs[2].style_id, "inline");

    let underover = extract(
        "<munderover><mo>\u{2211}</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n</mi></munderover>",
    );
    assert_eq!(joined(&underover), "\u{2211}i=1n");
    assert_eq!(
        underover
            .iter()
            .map(|run| run.baseline_shift)
            .collect::<Vec<_>>(),
        vec![
            BaselineShift::Normal,
            BaselineShift::Sub,
            BaselineShift::Sub,
            BaselineShift::Sub,
            BaselineShift::Sup,
        ]
    );
    assert_eq!(
        underover
            .iter()
            .map(|run| run.font_size_scale)
            .collect::<Vec<_>>(),
        vec![1.0, 0.7, 0.7, 0.7, 0.7]
    );
    assert_eq!(underover[0].style_id, "inline");
    assert_eq!(underover[4].style_id, "math_identifier");
}

#[test]
fn extracts_fraction_slash_and_scales() {
    let runs = extract("<mfrac><mi>a</mi><mi>b</mi></mfrac>");
    assert_eq!(runs.len(), 3);

    assert_eq!(runs[0].text, "a");
    assert_eq!(runs[0].style_id, "math_identifier");
    assert_eq!(runs[0].baseline_shift, BaselineShift::Sup);
    assert_eq!(runs[0].font_size_scale, 0.7);

    assert_eq!(runs[1].text, "/");
    assert_eq!(runs[1].style_id, "inline");
    assert_eq!(runs[1].baseline_shift, BaselineShift::Normal);
    assert_eq!(runs[1].font_size_scale, 1.0);

    assert_eq!(runs[2].text, "b");
    assert_eq!(runs[2].style_id, "math_identifier");
    assert_eq!(runs[2].baseline_shift, BaselineShift::Sub);
    assert_eq!(runs[2].font_size_scale, 0.7);

    assert_eq!(joined(&runs), "a/b");
}

#[test]
fn fraction_text_order_nests_and_rounds_scales() {
    let runs = extract("<mfrac><mfrac><mi>a</mi><mi>b</mi></mfrac><mi>c</mi></mfrac>");
    let texts: Vec<&str> = runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(texts, vec!["a", "/", "b", "/", "c"]);
    assert_eq!(joined(&runs), "a/b/c");

    assert_eq!(runs[0].baseline_shift, BaselineShift::Sup);
    assert_eq!(runs[0].font_size_scale, 0.49);
    assert_eq!(runs[1].text, "/");
    assert_eq!(runs[1].baseline_shift, BaselineShift::Sup);
    assert_eq!(runs[1].font_size_scale, 0.7);
    assert_eq!(runs[1].style_id, "inline");
    assert_eq!(runs[2].baseline_shift, BaselineShift::Sub);
    assert_eq!(runs[2].font_size_scale, 0.49);
    assert_eq!(runs[3].baseline_shift, BaselineShift::Normal);
    assert_eq!(runs[3].font_size_scale, 1.0);
    assert_eq!(runs[4].baseline_shift, BaselineShift::Sub);
    assert_eq!(runs[4].font_size_scale, 0.7);
}

#[test]
fn walks_nested_mrow_transparently() {
    let runs = extract(
        "<mrow><mi>a</mi><mrow><mo>+</mo><mn>1</mn></mrow><mstyle><mi>b</mi></mstyle></mrow>",
    );
    let texts: Vec<&str> = runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(texts, vec!["a", "+", "1", "b"]);
    assert_eq!(runs[0].style_id, "math_identifier");
    assert_eq!(runs[1].style_id, "inline");
    assert_eq!(runs[2].style_id, "inline");
    assert_eq!(runs[3].style_id, "math_identifier");
    assert!(runs
        .iter()
        .all(|run| run.baseline_shift == BaselineShift::Normal));
    assert!(runs.iter().all(|run| run.font_size_scale == 1.0));
}

#[test]
fn walks_transparent_containers() {
    for body in [
        "<menclose><mi>a</mi></menclose>",
        "<mphantom><mi>a</mi></mphantom>",
        "<mpadded><mi>a</mi></mpadded>",
        "<merror><mi>a</mi></merror>",
        "<semantics><mi>a</mi></semantics>",
        "<unknown><mi>a</mi></unknown>",
    ] {
        let runs = extract(body);
        assert_eq!(joined(&runs), "a", "body: {body}");
        assert_eq!(runs[0].style_id, "math_identifier", "body: {body}");
    }
}

#[test]
fn propagates_base_style_inline() {
    let runs = extract("<mn>2</mn><mo>+</mo><mtext>kg</mtext><ms>s</ms>");
    assert_eq!(runs.len(), 4);
    assert_eq!(runs[0].text, "2");
    assert_eq!(runs[1].text, "+");
    assert_eq!(runs[2].text, "kg");
    assert_eq!(runs[3].text, "s");
    assert!(runs.iter().all(|run| run.style_id == "inline"));
    assert!(runs
        .iter()
        .all(|run| run.baseline_shift == BaselineShift::Normal));
    assert!(runs.iter().all(|run| run.font_size_scale == 1.0));
}

#[test]
fn default_base_style_is_math() {
    let extractor = InlineRunExtractor::default();
    assert_eq!(extractor.base_style, "math");
    let runs = extractor.extract_from_xml(&xml("<mn>2</mn><mi>x</mi>"));
    assert_eq!(runs[0].style_id, "math");
    assert_eq!(runs[1].style_id, "math_identifier");

    assert_eq!(
        extract_from_xml(&xml("<mi>x</mi><mo>+</mo>"), "inline"),
        extract("<mi>x</mi><mo>+</mo>")
    );
}

#[test]
fn skips_empty_token_values() {
    let runs = extract("<mrow><mi></mi><mi/><mn>1</mn><mo></mo></mrow>");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].text, "1");
    assert_eq!(runs[0].style_id, "inline");
}

#[test]
fn nested_subscript_scales_round_to_four_decimals() {
    let runs = extract("<msub><mi>x</mi><msub><mi>i</mi><mi>j</mi></msub></msub>");
    assert_eq!(joined(&runs), "xij");
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].baseline_shift, BaselineShift::Normal);
    assert_eq!(runs[0].font_size_scale, 1.0);
    assert_eq!(runs[1].baseline_shift, BaselineShift::Sub);
    assert_eq!(runs[1].font_size_scale, 0.7);
    assert_eq!(runs[2].baseline_shift, BaselineShift::Sub);
    assert_eq!(runs[2].font_size_scale, 0.49);
}

#[test]
fn parses_documents_without_namespace_and_with_prefixed_names() {
    let plain = extract_from_xml("<math><mi>n</mi><mo>+</mo><mn>1</mn></math>", "inline");
    assert_eq!(joined(&plain), "n+1");
    assert_eq!(plain[0].style_id, "math_identifier");
    assert_eq!(plain[1].style_id, "inline");

    let prefixed = extract_from_xml(
        r#"<m:math xmlns:m="http://www.w3.org/1998/Math/MathML"><m:mi>n</m:mi><m:mo>+</m:mo><m:mn>1</m:mn></m:math>"#,
        "inline",
    );
    assert_eq!(joined(&prefixed), "n+1");
    assert_eq!(prefixed[0].style_id, "math_identifier");
    assert_eq!(prefixed[1].style_id, "inline");
}

#[test]
fn inline_run_constructor_defaults_and_predicates() {
    let run = InlineRun::new("x", "math");
    assert_eq!(run.text, "x");
    assert_eq!(run.style_id, "math");
    assert_eq!(run.href, None);
    assert_eq!(run.baseline_shift, BaselineShift::Normal);
    assert_eq!(run.font_size_scale, 1.0);
    assert!(!run.subscript());
    assert!(!run.superscript());

    let mut sub = InlineRun::new("i", "inline");
    sub.baseline_shift = BaselineShift::Sub;
    assert!(sub.subscript());
    assert!(!sub.superscript());

    let mut sup = InlineRun::new("2", "inline");
    sup.baseline_shift = BaselineShift::Sup;
    assert!(sup.superscript());
    assert!(!sup.subscript());
}
