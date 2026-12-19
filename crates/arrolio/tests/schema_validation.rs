use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

const MODELS: [&str; 5] = ["content", "layoutspec", "psm", "pps", "diagnostics"];

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap())
        .unwrap_or_else(|err| panic!("{} is valid JSON: {err}", path.display()))
}

/// Inline the shared `common` and `diagnostics` definitions into a model
/// schema so the validator needs no external ref resolver.
fn merged_schema(model: &str) -> Value {
    let dir = schemas_dir();
    let mut schema = read_json(&dir.join(format!("{model}.schema.json")));
    let common = read_json(&dir.join("common.schema.json"));
    let diagnostics = read_json(&dir.join("diagnostics.schema.json"));

    let mut defs = schema
        .get("$defs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for source in [&common, &diagnostics] {
        if let Some(source_defs) = source.get("$defs").and_then(Value::as_object) {
            for (name, value) in source_defs {
                defs.entry(name.clone()).or_insert_with(|| value.clone());
            }
        }
    }
    schema
        .as_object_mut()
        .expect("schema is an object")
        .insert("$defs".to_string(), Value::Object(defs));
    rewrite_refs(&mut schema);
    schema
}

fn rewrite_refs(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if key == "$ref" {
                    if let Value::String(text) = child {
                        if let Some(rest) = text.strip_prefix("common.schema.json#/") {
                            *text = format!("#/{rest}");
                        } else if let Some(rest) = text.strip_prefix("diagnostics.schema.json#/") {
                            *text = format!("#/{rest}");
                        }
                    }
                } else {
                    rewrite_refs(child);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_refs(item);
            }
        }
        _ => {}
    }
}

fn validate(model: &str, document: &Value) -> Result<(), String> {
    let schema = merged_schema(model);
    let validator = jsonschema::validator_for(&schema).map_err(|err| err.to_string())?;
    validator.validate(document).map_err(|err| err.to_string())
}

fn fixtures(model: &str, prefix: &str) -> Vec<PathBuf> {
    let dir = schemas_dir().join("fixtures").join(model);
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|err| panic!("fixtures dir {} readable: {err}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().starts_with(prefix))
                .unwrap_or(false)
        })
        .collect();
    files.sort();
    files
}

#[test]
fn valid_fixtures_validate_against_their_schemas() {
    let mut checked = 0;
    for model in MODELS {
        for path in fixtures(model, "valid-") {
            let document = read_json(&path);
            let result = validate(model, &document);
            assert!(
                result.is_ok(),
                "{} should validate against {model}.schema.json: {:?}",
                path.display(),
                result.err()
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 7,
        "expected at least 7 valid fixtures, checked {checked}"
    );
}

#[test]
fn invalid_fixtures_are_rejected_by_their_schemas() {
    let mut checked = 0;
    for model in MODELS {
        for path in fixtures(model, "invalid-") {
            let document = read_json(&path);
            let result = validate(model, &document);
            assert!(
                result.is_err(),
                "{} should be rejected by {model}.schema.json",
                path.display()
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 5,
        "expected at least 5 invalid fixtures, checked {checked}"
    );
}

#[test]
fn pps_glyph_run_accepts_run_decorations_and_rejects_unknown_kinds() {
    let path = schemas_dir().join("fixtures/pps/valid-minimal.json");
    let mut document = read_json(&path);
    document["ops"][2]["run"]["decorations"] = serde_json::json!([
        {"kind": "side-line", "side": "left"},
        {"kind": "emphasis-dot", "side": "under"},
        {"kind": "wavy"}
    ]);
    let result = validate("pps", &document);
    assert!(result.is_ok(), "{result:?}");
    document["ops"][2]["run"]["decorations"][0]["kind"] = serde_json::json!("double-underline");
    assert!(validate("pps", &document).is_err());
}

#[test]
fn psm_fragment_accepts_continuation_and_rejects_non_boolean() {
    let path = schemas_dir().join("fixtures/psm/valid-minimal.json");
    let mut document = read_json(&path);
    document["streams"][0]["fragments"][0]["continuation"] = serde_json::json!(true);
    let result = validate("psm", &document);
    assert!(result.is_ok(), "{result:?}");
    document["streams"][0]["fragments"][0]["continuation"] = serde_json::json!("yes");
    assert!(validate("psm", &document).is_err());
}

#[test]
fn psm_style_accepts_break_and_keep_vocabulary() {
    let path = schemas_dir().join("fixtures/psm/valid-minimal.json");
    let mut document = read_json(&path);
    document["pages"][0]["regions"][0]["items"][0]["style"] = serde_json::json!({
        "breaks": {"before": "page", "after": "column", "inside": "avoid"},
        "keep": {
            "with_next": true,
            "together": true,
            "first": 1,
            "last": 1,
            "widows": 2,
            "orphans": 3
        }
    });
    let result = validate("psm", &document);
    assert!(result.is_ok(), "{result:?}");
    document["pages"][0]["regions"][0]["items"][0]["style"]["breaks"]["before"] =
        serde_json::json!("sometimes");
    assert!(validate("psm", &document).is_err());
    document["pages"][0]["regions"][0]["items"][0]["style"]["breaks"]["before"] =
        serde_json::json!("auto");
    document["pages"][0]["regions"][0]["items"][0]["style"]["keep"]["widows"] =
        serde_json::json!(-1);
    assert!(validate("psm", &document).is_err());
}
