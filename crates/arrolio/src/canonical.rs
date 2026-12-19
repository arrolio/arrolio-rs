//! Deterministic JSON serialization: sorted object keys, fixed formatting.

use serde::Serialize;
use serde_json::Value;

use crate::error::ModelError;

/// Serialize a value to a JSON tree with recursively sorted object keys.
pub fn canonical_value<T: Serialize>(value: &T) -> Result<Value, ModelError> {
    Ok(sort_keys(serde_json::to_value(value)?))
}

/// Serialize a value to canonical pretty-printed JSON (sorted keys).
pub fn canonical_json<T: Serialize>(value: &T) -> Result<String, ModelError> {
    Ok(serde_json::to_string_pretty(&canonical_value(value)?)?)
}

/// Serialize a value to canonical compact JSON (sorted keys).
pub fn canonical_compact_json<T: Serialize>(value: &T) -> Result<String, ModelError> {
    Ok(serde_json::to_string(&canonical_value(value)?)?)
}

fn sort_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<String> = map.keys().cloned().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                if let Some(child) = map.get(&key) {
                    out.insert(key.clone(), sort_keys(child.clone()));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sort_keys).collect()),
        other => other,
    }
}
