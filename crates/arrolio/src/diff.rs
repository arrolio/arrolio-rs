//! layout.json (PSM) diff harness: deterministic structural diff of two
//! JSON documents with JSON-pointer paths, mirroring the Ruby
//! `Arrolio::Harness::LayoutJsonDiff`.

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Changed,
    Missing,
    Unexpected,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    pub path: String,
    pub kind: DiffKind,
    pub expected: Option<Value>,
    pub actual: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiffResult {
    pub equal: bool,
    pub differences: Vec<Difference>,
}

/// Diff two JSON values. Object keys and array indices are compared in
/// deterministic order; paths are JSON pointers (`/` for the root).
pub fn diff_json(expected: &Value, actual: &Value) -> DiffResult {
    let mut differences = Vec::new();
    compare(expected, actual, "", &mut differences);
    DiffResult {
        equal: differences.is_empty(),
        differences,
    }
}

fn compare(expected: &Value, actual: &Value, path: &str, out: &mut Vec<Difference>) {
    match (expected, actual) {
        (Value::Object(expected_map), Value::Object(actual_map)) => {
            let mut keys: Vec<&String> = expected_map.keys().chain(actual_map.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                let child = format!("{path}/{key}");
                match (expected_map.get(key), actual_map.get(key)) {
                    (None, Some(actual_value)) => out.push(Difference {
                        path: pointer(&child),
                        kind: DiffKind::Unexpected,
                        expected: None,
                        actual: Some(actual_value.clone()),
                    }),
                    (Some(expected_value), None) => out.push(Difference {
                        path: pointer(&child),
                        kind: DiffKind::Missing,
                        expected: Some(expected_value.clone()),
                        actual: None,
                    }),
                    (Some(expected_value), Some(actual_value)) => {
                        compare(expected_value, actual_value, &child, out);
                    }
                    (None, None) => {}
                }
            }
        }
        (Value::Array(expected_items), Value::Array(actual_items)) => {
            let length = expected_items.len().max(actual_items.len());
            for index in 0..length {
                let child = format!("{path}/{index}");
                match (expected_items.get(index), actual_items.get(index)) {
                    (None, Some(actual_value)) => out.push(Difference {
                        path: pointer(&child),
                        kind: DiffKind::Unexpected,
                        expected: None,
                        actual: Some(actual_value.clone()),
                    }),
                    (Some(expected_value), None) => out.push(Difference {
                        path: pointer(&child),
                        kind: DiffKind::Missing,
                        expected: Some(expected_value.clone()),
                        actual: None,
                    }),
                    (Some(expected_value), Some(actual_value)) => {
                        compare(expected_value, actual_value, &child, out);
                    }
                    (None, None) => {}
                }
            }
        }
        (expected_value, actual_value) if expected_value != actual_value => {
            out.push(Difference {
                path: pointer(path),
                kind: DiffKind::Changed,
                expected: Some(expected_value.clone()),
                actual: Some(actual_value.clone()),
            });
        }
        _ => {}
    }
}

fn pointer(path: &str) -> String {
    if path.is_empty() {
        "/".to_string()
    } else {
        path.to_string()
    }
}
