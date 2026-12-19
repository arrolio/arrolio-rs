use arrolio::language::{parse_pps, parse_psm};
use parsanol::PargArtifact;

const ARTIFACT: &str = include_str!("../../../grammars/artifacts/arrolio-model.json");
const SOURCE: &str = include_str!("../../../grammars/arrolio-model.parg");

#[test]
fn embedded_grammar_artifact_loads_and_replays_its_suite() {
    let artifact = PargArtifact::from_json(ARTIFACT).expect("artifact envelope verifies");
    assert_eq!(artifact.grammar_name(), Some("ArrolioModel"));
    assert_eq!(artifact.entry_names(), vec!["main"]);
    let failures = artifact.run_tests();
    assert!(
        failures.is_empty(),
        "embedded grammar suite failures: {failures:?}"
    );
}

#[test]
fn embedded_grammar_artifact_matches_its_source() {
    let artifact = PargArtifact::from_json(ARTIFACT).expect("artifact envelope verifies");
    assert_eq!(artifact.source(), Some(SOURCE));
}

#[test]
fn parg_parse_failures_are_typed_language_errors_with_location() {
    let error = parse_psm("psm \"0.1.0\" {\n  document: {\n").unwrap_err();
    match error {
        arrolio::ModelError::Language {
            line,
            column,
            message,
        } => {
            assert!(line >= 1);
            assert!(column >= 1);
            assert!(!message.is_empty());
        }
        other => panic!("expected language error, got {other:?}"),
    }
}

#[test]
fn both_dialects_parse_through_the_same_grammar_entry() {
    assert!(parse_psm("psm \"0.1.0\" {}\n").is_err());
    assert!(parse_pps("pps \"0.1.0\" {}\n").is_err());
    // Empty bodies parse to empty documents and fail at the model layer
    // (missing required fields), not at the syntax layer.
    let error = parse_pps("pps \"0.1.0\" {}\n").unwrap_err();
    match error {
        arrolio::ModelError::Language { line, .. } => assert_eq!(line, 0),
        other => panic!("expected model-layer language error, got {other:?}"),
    }
}
