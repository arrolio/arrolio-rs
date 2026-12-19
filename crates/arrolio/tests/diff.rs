use serde_json::json;

use arrolio::diff::{diff_json, DiffKind};

#[test]
fn identical_documents_are_equal() {
    let document = json!({"pages": [{"number": 1}], "title": "x"});
    let result = diff_json(&document, &document);
    assert!(result.equal);
    assert!(result.differences.is_empty());
}

#[test]
fn changed_values_report_json_pointer_paths() {
    let expected = json!({"page": {"number": 1, "master": "body"}});
    let actual = json!({"page": {"number": 2, "master": "body"}});
    let result = diff_json(&expected, &actual);
    assert!(!result.equal);
    assert_eq!(result.differences.len(), 1);
    let difference = &result.differences[0];
    assert_eq!(difference.path, "/page/number");
    assert_eq!(difference.kind, DiffKind::Changed);
    assert_eq!(difference.expected, Some(json!(1)));
    assert_eq!(difference.actual, Some(json!(2)));
}

#[test]
fn missing_and_unexpected_keys_are_reported() {
    let expected = json!({"a": 1, "gone": true});
    let actual = json!({"a": 1, "extra": "x"});
    let result = diff_json(&expected, &actual);
    let kinds: Vec<(String, DiffKind)> = result
        .differences
        .iter()
        .map(|difference| (difference.path.clone(), difference.kind))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("/extra".to_string(), DiffKind::Unexpected),
            ("/gone".to_string(), DiffKind::Missing),
        ]
    );
}

#[test]
fn array_length_differences_are_reported() {
    let expected = json!({"items": [1, 2]});
    let actual = json!({"items": [1, 2, 3]});
    let result = diff_json(&expected, &actual);
    assert_eq!(result.differences.len(), 1);
    assert_eq!(result.differences[0].path, "/items/2");
    assert_eq!(result.differences[0].kind, DiffKind::Unexpected);
}

#[test]
fn type_mismatch_is_a_changed_difference() {
    let result = diff_json(&json!({"a": [1]}), &json!({"a": {"b": 1}}));
    assert_eq!(result.differences.len(), 1);
    assert_eq!(result.differences[0].path, "/a");
    assert_eq!(result.differences[0].kind, DiffKind::Changed);
}
