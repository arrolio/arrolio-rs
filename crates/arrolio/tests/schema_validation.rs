#[path = "common/schema.rs"]
mod schema;

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

const MODELS: [&str; 5] = ["content", "layoutspec", "psm", "pps", "diagnostics"];

fn schemas_dir() -> PathBuf {
    schema::schemas_dir()
}

fn read_json(path: &std::path::Path) -> Value {
    schema::read_json(path)
}

fn validate(model: &str, document: &Value) -> Result<(), String> {
    schema::validate(model, document)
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

#[test]
fn model_schemas_declare_the_envelope_and_compile() {
    let models = [
        ("content", arrolio::CONTENT_SCHEMA),
        ("layoutspec", arrolio::LAYOUTSPEC_SCHEMA),
        ("psm", arrolio::PSM_SCHEMA),
        ("pps", arrolio::PPS_SCHEMA),
        ("diagnostics", arrolio::DIAGNOSTICS_SCHEMA),
    ];
    for (model, schema_id) in models {
        let raw = read_json(&schemas_dir().join(format!("{model}.schema.json")));
        assert_eq!(
            raw["$id"],
            json!(format!("https://arrolio.org/schemas/{model}.schema.json"))
        );
        assert_eq!(
            raw["$schema"],
            json!("https://json-schema.org/draft/2020-12/schema")
        );
        assert_eq!(raw["properties"]["schema"]["const"], json!(schema_id));
        assert_eq!(
            raw["properties"]["schema_version"]["const"],
            json!(arrolio::SCHEMA_VERSION)
        );
        let merged = schema::merged_schema(model);
        assert!(
            jsonschema::validator_for(&merged).is_ok(),
            "{model}.schema.json should compile as JSON Schema"
        );
    }
}
