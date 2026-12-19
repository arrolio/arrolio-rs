//! Shared JSON Schema loading and validation helpers for the integration
//! tests. Inline the shared `common` and `diagnostics` definitions into a
//! model schema so the validator needs no external ref resolver.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

pub fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

pub fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap())
        .unwrap_or_else(|err| panic!("{} is valid JSON: {err}", path.display()))
}

pub fn merged_schema(model: &str) -> Value {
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

pub fn validate(model: &str, document: &Value) -> Result<(), String> {
    let schema = merged_schema(model);
    let validator = jsonschema::validator_for(&schema).map_err(|err| err.to_string())?;
    validator.validate(document).map_err(|err| err.to_string())
}
