use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use arrolio::error::ModelError;
use arrolio::flavor::{Manifest, Registry};

fn fixture(flavor: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors")
        .join(flavor)
}

fn temp_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "arrolio-flavor-test-{name}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&path).expect("temp dir created");
    path
}

fn hash_of(manifest: &Manifest) -> u64 {
    let mut hasher = DefaultHasher::new();
    manifest.hash(&mut hasher);
    hasher.finish()
}

#[test]
fn registry_registers_and_retrieves_a_flavor_pipeline() {
    let mut registry: Registry<&str> = Registry::new();
    registry.register("test_flavor", "pipeline-class");
    assert_eq!(
        registry.lookup("test_flavor").expect("registered"),
        &"pipeline-class"
    );
}

#[test]
fn registry_lookup_unknown_flavor_mentions_name_and_registered_names() {
    let mut registry: Registry<String> = Registry::new();
    registry.register("existing", "pipeline".to_string());
    let error = registry.lookup("nonexistent").expect_err("unknown flavor");
    let message = error.to_string();
    assert!(message.contains("nonexistent"), "message: {message}");
    assert!(message.contains("existing"), "message: {message}");
}

#[test]
fn registry_registered_checks_membership() {
    let mut registry: Registry<String> = Registry::new();
    registry.register("x", "pipeline".to_string());
    assert!(registry.registered("x"));
    assert!(!registry.registered("y"));
}

#[test]
fn registry_names_lists_all_registered_flavors() {
    let mut registry: Registry<String> = Registry::new();
    registry.register("a", "pa".to_string());
    registry.register("b", "pb".to_string());
    let mut names = registry.names();
    names.sort_unstable();
    assert_eq!(names, vec!["a", "b"]);
}

#[test]
fn registry_reset_clears_all_registrations() {
    let mut registry: Registry<String> = Registry::new();
    registry.register("x", "pipeline".to_string());
    registry.reset();
    assert!(registry.names().is_empty());
    assert!(registry.is_empty());
    assert!(!registry.registered("x"));
}

#[test]
fn manifest_loads_the_sample_fixture() {
    let dir = fixture("sample");
    let manifest = Manifest::load(&dir).expect("sample manifest loads");
    assert_eq!(manifest.name, "sample");
    assert_eq!(manifest.version, "0.1.0");
    assert_eq!(manifest.doctypes, vec!["article".to_string()]);
    assert_eq!(
        manifest.description.as_deref(),
        Some("Synthetic sample flavor for arrolio gem specs (non-Metanorma-safe)")
    );
    assert_eq!(manifest.upstream, serde_json::json!({}));
    assert!(manifest.required_fonts.is_empty());
    assert!(manifest.optional_fonts.is_empty());
    assert_eq!(manifest.path, dir.join("manifest.yml"));
    assert_eq!(
        manifest.config_files.get("layout_spec").map(String::as_str),
        Some("layout_spec.yml")
    );
}

#[test]
fn manifest_loads_the_altvocab_fixture() {
    let manifest = Manifest::load(fixture("altvocab")).expect("altvocab manifest loads");
    assert_eq!(manifest.name, "altvocab");
    assert_eq!(manifest.doctypes, vec!["article".to_string()]);
}

#[test]
fn manifest_config_path_for_resolves_paths_under_the_flavor_dir() {
    let dir = fixture("sample");
    let manifest = Manifest::load(&dir).expect("sample manifest loads");
    assert_eq!(
        manifest.config_path_for("layout_spec", &dir),
        Some(dir.join("layout_spec.yml"))
    );
    assert_eq!(
        manifest.config_path_for("adapter_rules", &dir),
        Some(dir.join("adapter_rules.yml"))
    );
    assert_eq!(
        manifest.config_path_for_role("flow_rules"),
        Some(dir.join("flow_rules.yml"))
    );
}

#[test]
fn manifest_config_path_for_returns_none_for_unknown_roles() {
    let dir = fixture("sample");
    let manifest = Manifest::load(&dir).expect("sample manifest loads");
    assert_eq!(manifest.config_path_for("nonexistent", &dir), None);
    assert_eq!(manifest.config_path_for_role("nonexistent"), None);
}

#[test]
fn manifest_load_rejects_a_missing_manifest_file() {
    let dir = temp_dir("missing");
    let error = Manifest::load(&dir).expect_err("missing manifest must fail");
    match error {
        ModelError::Flavor {
            message,
            flavor_dir,
            manifest_path,
            ..
        } => {
            assert!(
                message.contains("manifest.yml not found"),
                "message: {message}"
            );
            assert!(flavor_dir
                .unwrap_or_default()
                .contains("arrolio-flavor-test-missing"));
            assert!(manifest_path.unwrap_or_default().ends_with("manifest.yml"));
        }
        other => panic!("expected Flavor error, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn manifest_load_rejects_a_non_mapping_yaml_document() {
    let dir = temp_dir("not-mapping");
    std::fs::write(dir.join("manifest.yml"), "- just\n- a\n- list").expect("write");
    let error = Manifest::load(&dir).expect_err("non-mapping must fail");
    let message = error.to_string();
    assert!(message.contains("not a YAML mapping"), "message: {message}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn manifest_load_reports_missing_required_fields() {
    let dir = temp_dir("missing-fields");
    std::fs::write(dir.join("manifest.yml"), "name: incomplete\n").expect("write");
    let error = Manifest::load(&dir).expect_err("missing fields must fail");
    match error {
        ModelError::Flavor {
            message,
            missing_fields,
            ..
        } => {
            assert!(
                message.contains("missing required fields"),
                "message: {message}"
            );
            assert!(missing_fields.iter().any(|field| field == "version"));
            assert!(missing_fields.iter().any(|field| field == "config_files"));
            assert!(!missing_fields.iter().any(|field| field == "name"));
        }
        other => panic!("expected Flavor error, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn manifest_load_rejects_a_declared_config_file_that_does_not_exist() {
    let dir = temp_dir("missing-config");
    std::fs::write(
        dir.join("manifest.yml"),
        "name: broken\nversion: 1.0.0\nconfig_files:\n  layout_spec: missing.yml\n  adapter_rules: missing.yml\n  flow_rules: missing.yml\n",
    )
    .expect("write");
    let error = Manifest::load(&dir).expect_err("missing config file must fail");
    match error {
        ModelError::Flavor {
            message,
            missing_role,
            ..
        } => {
            assert!(message.contains("does not exist"), "message: {message}");
            assert!(
                message.contains("layout_spec=missing.yml"),
                "message: {message}"
            );
            assert_eq!(missing_role.as_deref(), Some("layout_spec"));
        }
        other => panic!("expected Flavor error, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn manifest_value_equality_and_hash_match_for_same_path() {
    let dir = fixture("sample");
    let a = Manifest::load(&dir).expect("loads");
    let b = Manifest::load(&dir).expect("loads");
    assert_eq!(a, b);
    assert_eq!(hash_of(&a), hash_of(&b));
}
