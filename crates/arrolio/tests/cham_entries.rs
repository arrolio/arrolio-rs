use arrolio::cham::{parse_annotations, parse_target};
use arrolio::content::{Headword, NodeRefTarget, Target, ValueOrInlines};
use arrolio::diagnostics::{DiagnosticSource, DiagnosticStage, Severity};

const TEXT: &str = "\
## 注釋
{1} pron type=hom lang=cmn [xíng][行]
{2} meaning [行走]
@title commentary [piece title note]
@verse:1:0-2 collation source=skqs [variant][note]
{3x} meaning [x]
{4} meaning
@contributor: A010
@role: annotator
";

#[test]
fn parses_marker_target_entries_into_annotations_with_params_and_brackets() {
    let parsed = parse_annotations(TEXT);
    let annotation = &parsed.annotations[0];
    assert_eq!(annotation.target, Target::Marker { marker_id: 1 });
    assert_eq!(annotation.kind, "pron");
    let params = annotation.params.as_ref().expect("params present");
    assert_eq!(params.get("type").map(String::as_str), Some("hom"));
    assert_eq!(params.get("lang").map(String::as_str), Some("cmn"));
    assert_eq!(
        annotation.headword,
        Some(Headword::Text("xíng".to_string()))
    );
    assert_eq!(
        annotation.value,
        Some(ValueOrInlines::Text("行".to_string()))
    );
    assert_eq!(annotation.id, "cham-2");
}

#[test]
fn parses_single_bracket_values_and_named_targets() {
    let parsed = parse_annotations(TEXT);
    let annotations = &parsed.annotations;
    assert_eq!(annotations.len(), 4);
    assert_eq!(annotations[1].target, Target::Marker { marker_id: 2 });
    assert_eq!(annotations[1].headword, None);
    assert_eq!(
        annotations[1].value,
        Some(ValueOrInlines::Text("行走".to_string()))
    );
    assert_eq!(
        annotations[2].target,
        Target::NodeRef {
            target: NodeRefTarget::Title
        }
    );
    assert_eq!(annotations[2].kind, "commentary");
    assert_eq!(
        annotations[2].value,
        Some(ValueOrInlines::Text("piece title note".to_string()))
    );
}

#[test]
fn parses_verse_range_targets_with_two_brackets() {
    let parsed = parse_annotations(TEXT);
    let annotation = &parsed.annotations[3];
    assert_eq!(
        annotation.target,
        Target::VerseRange {
            line: 1,
            char: Some(0),
            end: Some(2),
            whole: None,
        }
    );
    assert_eq!(
        annotation.headword,
        Some(Headword::Text("variant".to_string()))
    );
    assert_eq!(
        annotation.value,
        Some(ValueOrInlines::Text("note".to_string()))
    );
    let params = annotation.params.as_ref().expect("params present");
    assert_eq!(params.get("source").map(String::as_str), Some("skqs"));
}

#[test]
fn skips_section_directives_and_emits_diagnostics_for_malformed_lines() {
    let parsed = parse_annotations(TEXT);
    let codes: Vec<&str> = parsed
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, vec!["ARO-CONTENT-001", "ARO-CONTENT-001"]);
    assert!(parsed.diagnostics[0].message.contains("{3x}"));
    assert!(parsed
        .diagnostics
        .last()
        .expect("diagnostic")
        .message
        .contains("missing [value] bracket"));
    assert_eq!(
        parsed.diagnostics[1].message,
        "Malformed CHAM annotation entry on line 7: missing [value] bracket"
    );
    for diagnostic in &parsed.diagnostics {
        assert_eq!(diagnostic.severity, Severity::Warning);
    }
    match &parsed.diagnostics[1].source {
        Some(DiagnosticSource::Structured(source)) => {
            assert_eq!(source.stage, Some(DiagnosticStage::Content));
            assert_eq!(source.path.as_deref(), Some("7"));
        }
        other => panic!("expected structured source, got {other:?}"),
    }
    match &parsed.diagnostics[0].source {
        Some(DiagnosticSource::Structured(source)) => {
            assert_eq!(source.stage, Some(DiagnosticStage::Content));
            assert_eq!(source.path.as_deref(), Some("6"));
        }
        other => panic!("expected structured source, got {other:?}"),
    }
}

#[test]
fn is_deterministic_across_parses() {
    let first = parse_annotations(TEXT);
    let second = parse_annotations(TEXT);
    assert_eq!(second.annotations, first.annotations);
    let first_codes: Vec<&str> = first
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    let second_codes: Vec<&str> = second
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(second_codes, first_codes);
}

#[test]
fn parse_target_covers_all_cham_target_syntaxes() {
    assert_eq!(parse_target("{12}"), Some(Target::Marker { marker_id: 12 }));
    assert_eq!(
        parse_target("@title"),
        Some(Target::NodeRef {
            target: NodeRefTarget::Title
        })
    );
    assert_eq!(
        parse_target("@full"),
        Some(Target::NodeRef {
            target: NodeRefTarget::Full
        })
    );
    assert_eq!(
        parse_target("@verse:1:0"),
        Some(Target::VerseRange {
            line: 1,
            char: Some(0),
            end: None,
            whole: None,
        })
    );
    assert_eq!(
        parse_target("@position:2:3-4"),
        Some(Target::VerseRange {
            line: 2,
            char: Some(3),
            end: Some(4),
            whole: None,
        })
    );
    assert_eq!(
        parse_target("@v:5"),
        Some(Target::VerseRange {
            line: 5,
            char: None,
            end: None,
            whole: Some(true),
        })
    );
    assert_eq!(
        parse_target("[明月]"),
        Some(Target::TextQuote {
            quote: "明月".to_string(),
            verse_hint: None,
        })
    );
    assert_eq!(
        parse_target("4[明]"),
        Some(Target::TextQuote {
            quote: "明".to_string(),
            verse_hint: Some(4),
        })
    );
    assert_eq!(parse_target("{3x}"), None);
    assert_eq!(parse_target("@bogus"), None);
    assert_eq!(parse_target("x[quote]"), None);
    assert_eq!(parse_target("@verse:1"), None);
}

#[test]
fn malformed_params_and_extra_brackets_emit_diagnostics() {
    let parsed = parse_annotations("{1} pron bad [x]\n{2} meaning [a][b][c]\n");
    assert_eq!(parsed.annotations.len(), 1);
    assert!(parsed.annotations[0]
        .params
        .as_ref()
        .expect("params")
        .is_empty());
    let messages: Vec<&str> = parsed
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert!(messages[0].contains("malformed param bad"));
    assert!(messages[1].contains("expected one or two [value] brackets"));
    assert!(messages
        .iter()
        .all(|message| message.contains("line 1") || message.contains("line 2")));
}

#[test]
fn blank_lines_headings_and_frontmatter_are_skipped() {
    let parsed = parse_annotations("\n---\n## heading\n{1} meaning [x]\n");
    assert_eq!(parsed.annotations.len(), 1);
    assert_eq!(parsed.annotations[0].id, "cham-4");
    assert!(parsed.diagnostics.is_empty());
}
