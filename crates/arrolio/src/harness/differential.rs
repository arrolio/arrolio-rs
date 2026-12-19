//! Ruby ↔ Rust differential artifact harness.
//!
//! Compares the JSON artifacts emitted by the Rust engine ("ours") with the
//! artifacts emitted by the Ruby reference implementation (oracle). Every
//! artifact is parsed and canonicalized (sorted object keys) before the
//! structural diff, so object key order and whitespace never count as
//! differences; every difference carries its JSON-pointer path and
//! expected/actual values (see [`crate::diff::diff_json`]).
//!
//! # Directory layout
//!
//! Both the `ours` and `oracle` directories use the same layout:
//!
//! * `layout.json` — Paged Stream Model artifact (required);
//! * `pps.json` — Page Presentation Stream artifact (optional; the
//!   first-page golden name `page-1.pps.json` is also accepted);
//! * `diagnostics/diagnostics.json` — diagnostics artifact (optional;
//!   `diagnostics.json` at the directory root is also accepted).
//!
//! Optional artifacts are compared only when present on both sides; a
//! missing optional artifact yields [`DifferentialReport::pps`] /
//! [`DifferentialReport::diagnostics`] equal to `None`.
//!
//! # Comparing artifacts
//!
//! [`compare_json_text`] (and its [`compare_layout_json`] alias) compare two
//! JSON artifact texts directly; [`differential_report`] compares two
//! artifact directories and returns a typed [`DifferentialReport`].
//!
//! # Ruby oracle test
//!
//! Generate the Ruby golden artifacts in the Ruby reference checkout:
//!
//! ```text
//! cd /path/to/arrolio/arrolio
//! bundle exec ruby scripts/layout_golden.rb
//! # writes spec/fixtures/golden/layout.json and
//! # spec/fixtures/golden/page-1.pps.json
//! ```
//!
//! Copy those files into an oracle directory and run the ignored Rust test
//! with `ARROLIO_ORACLE_DIR` pointing at that directory:
//!
//! ```text
//! ARROLIO_ORACLE_DIR=/path/to/oracle \
//!   cargo test --test differential_harness -- --ignored
//! ```
//!
//! Without `ARROLIO_ORACLE_DIR` the oracle test returns early; the standard
//! test suite never reads the Ruby checkout.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::canonical::canonical_value;
use crate::diff::{diff_json, DiffResult};
use crate::error::{ModelError, Result};

/// File name of the required Paged Stream Model artifact.
pub const LAYOUT_FILE: &str = "layout.json";
/// File name of the optional Page Presentation Stream artifact.
pub const PPS_FILE: &str = "pps.json";
/// Alternative optional PPS artifact name used by the golden suite
/// (`page-1.pps.json`, the first lowered page).
pub const PPS_FIRST_PAGE_FILE: &str = "page-1.pps.json";
/// Subdirectory holding the optional diagnostics artifact.
pub const DIAGNOSTICS_DIR: &str = "diagnostics";
/// File name of the optional diagnostics artifact.
pub const DIAGNOSTICS_FILE: &str = "diagnostics.json";

/// Compares two artifact texts after JSON canonicalization.
///
/// Both texts are parsed as JSON and canonicalized (sorted object keys),
/// then structurally diffed with [`diff_json`]. Object key order and
/// whitespace differences never count as differences.
///
/// # Errors
///
/// Returns [`ModelError::Json`] when either text is not valid JSON.
pub fn compare_json_text(expected: &str, actual: &str) -> Result<DiffResult> {
    let expected: Value = serde_json::from_str(expected)?;
    let expected = canonical_value(&expected)?;
    let actual: Value = serde_json::from_str(actual)?;
    let actual = canonical_value(&actual)?;
    Ok(diff_json(&expected, &actual))
}

/// Compares two `layout.json` (PSM) artifact texts after canonicalization.
///
/// Alias for [`compare_json_text`]; see there for canonicalization and
/// error semantics.
///
/// # Errors
///
/// Returns [`ModelError::Json`] when either text is not valid JSON.
pub fn compare_layout_json(expected: &str, actual: &str) -> Result<DiffResult> {
    compare_json_text(expected, actual)
}

/// Per-artifact comparison results for a Rust ("ours") output directory
/// against a Ruby reference ("oracle") output directory.
#[derive(Debug, Clone, PartialEq)]
pub struct DifferentialReport {
    /// Structural diff of `layout.json` (`expected` is the oracle, `actual`
    /// is ours); always compared.
    pub layout: DiffResult,
    /// Structural diff of the PPS artifact, when present on both sides.
    pub pps: Option<DiffResult>,
    /// Structural diff of the diagnostics artifact, when present on both
    /// sides.
    pub diagnostics: Option<DiffResult>,
    /// `true` when every compared artifact is equal.
    pub equal: bool,
}

/// Compares the artifacts in `ours` (Rust engine output) against `oracle`
/// (Ruby reference output), returning a typed [`DifferentialReport`].
///
/// `layout.json` is required in both directories. The optional PPS artifact
/// (`pps.json`, or the golden-suite `page-1.pps.json`) and diagnostics
/// artifact (`diagnostics/diagnostics.json`, or `diagnostics.json` at the
/// directory root) are compared only when present on both sides and are
/// `None` otherwise.
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when a required artifact is missing
/// (or unreadable), and [`ModelError::Json`] when a present artifact is not
/// valid JSON.
pub fn differential_report(ours: &Path, oracle: &Path) -> Result<DifferentialReport> {
    let layout = compare_artifact(
        &required_artifact(ours, LAYOUT_FILE)?,
        &required_artifact(oracle, LAYOUT_FILE)?,
    )?;
    let pps = match (optional_pps(ours), optional_pps(oracle)) {
        (Some(ours_path), Some(oracle_path)) => Some(compare_artifact(&ours_path, &oracle_path)?),
        _ => None,
    };
    let diagnostics = match (optional_diagnostics(ours), optional_diagnostics(oracle)) {
        (Some(ours_path), Some(oracle_path)) => Some(compare_artifact(&ours_path, &oracle_path)?),
        _ => None,
    };
    let equal = layout.equal
        && pps.as_ref().is_none_or(|result| result.equal)
        && diagnostics.as_ref().is_none_or(|result| result.equal);
    Ok(DifferentialReport {
        layout,
        pps,
        diagnostics,
        equal,
    })
}

fn compare_artifact(ours: &Path, oracle: &Path) -> Result<DiffResult> {
    let ours_text = read_artifact(ours)?;
    let oracle_text = read_artifact(oracle)?;
    compare_json_text(&oracle_text, &ours_text)
}

fn read_artifact(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|error| {
        ModelError::Validation(format!("cannot read artifact {}: {error}", path.display()))
    })
}

fn required_artifact(dir: &Path, name: &str) -> Result<PathBuf> {
    let path = dir.join(name);
    if path.is_file() {
        Ok(path)
    } else {
        Err(ModelError::Validation(format!(
            "missing required artifact {}",
            path.display()
        )))
    }
}

fn optional_pps(dir: &Path) -> Option<PathBuf> {
    let primary = dir.join(PPS_FILE);
    if primary.is_file() {
        return Some(primary);
    }
    let golden = dir.join(PPS_FIRST_PAGE_FILE);
    golden.is_file().then_some(golden)
}

fn optional_diagnostics(dir: &Path) -> Option<PathBuf> {
    let nested = dir.join(DIAGNOSTICS_DIR).join(DIAGNOSTICS_FILE);
    if nested.is_file() {
        return Some(nested);
    }
    let flat = dir.join(DIAGNOSTICS_FILE);
    flat.is_file().then_some(flat)
}
