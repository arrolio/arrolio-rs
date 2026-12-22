#![no_main]

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use serde_json::Value;

const MODELS: [&str; 5] = ["content", "layoutspec", "psm", "pps", "diagnostics"];

fn read_json(path: &PathBuf) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("schema reads"))
        .expect("schema is valid JSON")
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

fn merged_schema(dir: &PathBuf, model: &str) -> Value {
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

fn validators() -> &'static Vec<jsonschema::Validator> {
    static VALIDATORS: OnceLock<Vec<jsonschema::Validator>> = OnceLock::new();
    VALIDATORS.get_or_init(|| {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../schemas");
        MODELS
            .iter()
            .map(|model| {
                let schema = merged_schema(&dir, model);
                jsonschema::validator_for(&schema).expect("schema compiles")
            })
            .collect()
    })
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = arrolio::facade::validate_json(text);
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return;
    };
    for validator in validators() {
        let _ = validator.validate(&value);
    }
});
