//! Differential artifact harness tests (`arrolio::harness::differential`).
//!
//! The regular tests build temporary "ours" and "oracle" artifact
//! directories. The `#[ignore]`d oracle test compares the committed Rust
//! golden fixtures against Ruby-emitted artifacts when `ARROLIO_ORACLE_DIR`
//! is set:
//!
//! ```text
//! # In the Ruby reference checkout:
//! bundle exec ruby scripts/layout_golden.rb
//! # Copy spec/fixtures/golden/layout.json and page-1.pps.json into an
//! # oracle directory, then from arrolio-rs:
//! ARROLIO_ORACLE_DIR=/path/to/oracle \
//!   cargo test --test differential_harness -- --ignored
//! ```
//!
//! When `ARROLIO_ORACLE_DIR` is unset the test returns early, so the default
//! suite never reads the Ruby checkout.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;

use arrolio::diff::DiffKind;
use arrolio::error::ModelError;
use arrolio::harness::differential::{
    compare_json_text, compare_layout_json, differential_report, DifferentialReport,
};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "arrolio-differential-{}-{label}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temp dir creates");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.path.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("artifact parent creates");
        }
        fs::write(path, contents).expect("artifact writes");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_artifacts(dir: &TempDir, layout: &str, pps: Option<&str>, diagnostics: Option<&str>) {
    dir.write("layout.json", layout);
    if let Some(pps) = pps {
        dir.write("pps.json", pps);
    }
    if let Some(diagnostics) = diagnostics {
        dir.write("diagnostics/diagnostics.json", diagnostics);
    }
}

const LAYOUT_ORACLE: &str = r#"{
  "schema": "arrolio.psm",
  "schema_version": "0.1.0",
  "document": {"title": "Sample", "lang": "en"},
  "pages": [{"number": 1, "id": "pg1"}]
}"#;

const PPS_ORACLE: &str = r#"{
  "schema": "arrolio.pps",
  "schema_version": "0.1.0",
  "page": {"number": 1},
  "ops": []
}"#;

const DIAGNOSTICS_ORACLE: &str =
    r#"{"schema": "arrolio.diagnostics", "schema_version": "0.1.0", "diagnostics": []}"#;

#[test]
fn identical_artifact_dirs_report_equal() {
    let ours = TempDir::new("identical-ours");
    let oracle = TempDir::new("identical-oracle");
    for dir in [&ours, &oracle] {
        write_artifacts(
            dir,
            LAYOUT_ORACLE,
            Some(PPS_ORACLE),
            Some(DIAGNOSTICS_ORACLE),
        );
    }
    let report: DifferentialReport =
        differential_report(ours.path(), oracle.path()).expect("report");
    assert!(report.equal);
    assert!(report.layout.equal);
    assert!(report.layout.differences.is_empty());
    let pps = report.pps.expect("pps compared");
    assert!(pps.equal);
    assert!(pps.differences.is_empty());
    let diagnostics = report.diagnostics.expect("diagnostics compared");
    assert!(diagnostics.equal);
    assert!(diagnostics.differences.is_empty());
}

#[test]
fn optional_artifacts_are_compared_only_when_present_on_both_sides() {
    let ours = TempDir::new("optional-ours");
    let oracle = TempDir::new("optional-oracle");
    write_artifacts(&ours, LAYOUT_ORACLE, None, None);
    write_artifacts(&oracle, LAYOUT_ORACLE, None, None);
    let report = differential_report(ours.path(), oracle.path()).expect("report");
    assert!(report.equal);
    assert!(report.pps.is_none());
    assert!(report.diagnostics.is_none());

    // Present on one side only: skipped and reported as None.
    write_artifacts(&ours, LAYOUT_ORACLE, Some(PPS_ORACLE), None);
    let report = differential_report(ours.path(), oracle.path()).expect("report");
    assert!(report.equal);
    assert!(report.pps.is_none());
}

#[test]
fn changed_layout_field_reports_json_pointer_path() {
    let ours = TempDir::new("changed-ours");
    let oracle = TempDir::new("changed-oracle");
    let changed = LAYOUT_ORACLE.replace("\"Sample\"", "\"Changed\"");
    write_artifacts(&ours, &changed, None, None);
    write_artifacts(&oracle, LAYOUT_ORACLE, None, None);
    let report = differential_report(ours.path(), oracle.path()).expect("report");
    assert!(!report.equal);
    assert!(!report.layout.equal);
    assert_eq!(report.layout.differences.len(), 1);
    let difference = &report.layout.differences[0];
    assert_eq!(difference.path, "/document/title");
    assert_eq!(difference.kind, DiffKind::Changed);
    assert_eq!(difference.expected, Some(json!("Sample")));
    assert_eq!(difference.actual, Some(json!("Changed")));
}

#[test]
fn differing_pps_and_diagnostics_are_reported() {
    let ours = TempDir::new("diff-artifacts-ours");
    let oracle = TempDir::new("diff-artifacts-oracle");
    let pps_changed = PPS_ORACLE.replace("\"number\": 1", "\"number\": 2");
    let diagnostics_changed = r#"{"schema": "arrolio.diagnostics", "schema_version": "0.1.0", "diagnostics": [{"code": "ARO-PPS-001", "severity": "warning", "message": "dropped"}]}"#;
    write_artifacts(
        &ours,
        LAYOUT_ORACLE,
        Some(&pps_changed),
        Some(diagnostics_changed),
    );
    write_artifacts(
        &oracle,
        LAYOUT_ORACLE,
        Some(PPS_ORACLE),
        Some(DIAGNOSTICS_ORACLE),
    );
    let report = differential_report(ours.path(), oracle.path()).expect("report");
    assert!(!report.equal);
    assert!(report.layout.equal);
    let pps = report.pps.expect("pps compared");
    assert!(!pps.equal);
    assert_eq!(pps.differences.len(), 1);
    assert_eq!(pps.differences[0].path, "/page/number");
    assert_eq!(pps.differences[0].kind, DiffKind::Changed);
    let diagnostics = report.diagnostics.expect("diagnostics compared");
    assert!(!diagnostics.equal);
    assert_eq!(diagnostics.differences[0].path, "/diagnostics/0");
    assert_eq!(diagnostics.differences[0].kind, DiffKind::Unexpected);
}

#[test]
fn golden_pps_and_flat_diagnostics_names_are_accepted() {
    let ours = TempDir::new("names-ours");
    let oracle = TempDir::new("names-oracle");
    write_artifacts(&ours, LAYOUT_ORACLE, None, None);
    write_artifacts(&oracle, LAYOUT_ORACLE, None, None);
    ours.write("page-1.pps.json", PPS_ORACLE);
    oracle.write("page-1.pps.json", PPS_ORACLE);
    ours.write("diagnostics.json", DIAGNOSTICS_ORACLE);
    oracle.write("diagnostics.json", DIAGNOSTICS_ORACLE);
    let report = differential_report(ours.path(), oracle.path()).expect("report");
    assert!(report.equal);
    assert!(report.pps.expect("pps compared").equal);
    assert!(report.diagnostics.expect("diagnostics compared").equal);
}

#[test]
fn key_order_and_whitespace_do_not_count_as_differences() {
    let expected = "{\n  \"b\": 2,\n  \"a\": {\"y\": 1, \"x\": [1, 2]}\n}\n";
    let actual = r#"{"a":{"x":[1,2],"y":1},"b":2}"#;
    let result = compare_layout_json(expected, actual).expect("diff");
    assert!(result.equal);
    assert!(result.differences.is_empty());

    let ours = TempDir::new("canonical-ours");
    let oracle = TempDir::new("canonical-oracle");
    let compact = r#"{"document":{"lang":"en","title":"Sample"},"pages":[{"id":"pg1","number":1}],"schema":"arrolio.psm","schema_version":"0.1.0"}"#;
    write_artifacts(&ours, compact, None, None);
    write_artifacts(&oracle, LAYOUT_ORACLE, None, None);
    let report = differential_report(ours.path(), oracle.path()).expect("report");
    assert!(report.equal, "{:?}", report.layout.differences);
}

#[test]
fn invalid_json_and_missing_layout_are_errors() {
    let ours = TempDir::new("invalid-ours");
    let oracle = TempDir::new("invalid-oracle");
    write_artifacts(&ours, "{ not json", None, None);
    write_artifacts(&oracle, LAYOUT_ORACLE, None, None);
    let error = differential_report(ours.path(), oracle.path()).expect_err("invalid JSON rejected");
    assert!(matches!(error, ModelError::Json(_)), "{error:?}");

    write_artifacts(&ours, LAYOUT_ORACLE, None, None);
    let report = differential_report(ours.path(), oracle.path()).expect("report");
    assert!(report.equal);

    let missing = TempDir::new("missing-ours");
    let error = differential_report(missing.path(), oracle.path()).expect_err("missing layout");
    assert!(matches!(error, ModelError::Validation(_)), "{error:?}");

    let error = compare_json_text("{ not json", "{}").expect_err("invalid text rejected");
    assert!(matches!(error, ModelError::Json(_)), "{error:?}");
    let error = compare_layout_json("{}", "{ not json").expect_err("invalid text rejected");
    assert!(matches!(error, ModelError::Json(_)), "{error:?}");
}

/// Ruby-oracle gated test. Runs only when `ARROLIO_ORACLE_DIR` is set and the
/// test is explicitly selected with `--ignored`; without the variable it
/// returns early so CI never needs the Ruby checkout.
#[test]
#[ignore]
fn rust_goldens_match_ruby_oracle_when_env_set() {
    let Ok(oracle_dir) = std::env::var("ARROLIO_ORACLE_DIR") else {
        return;
    };
    if oracle_dir.trim().is_empty() {
        return;
    }
    let ours = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/golden");
    let oracle = PathBuf::from(&oracle_dir);
    let report = differential_report(&ours, &oracle).expect("differential report");
    assert!(
        report.equal,
        "Ruby oracle differs from the Rust golden fixtures: layout={:?} pps={:?} diagnostics={:?}",
        report.layout.differences,
        report.pps.as_ref().map(|result| &result.differences),
        report
            .diagnostics
            .as_ref()
            .map(|result| &result.differences),
    );
}
