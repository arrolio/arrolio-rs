//! PDF conformance validation via veraPDF, mirroring the Ruby
//! `Arrolio::Harness` tool wrappers.
//!
//! `verapdf` is invoked with a built-in validation flavour (`4`, `4f`,
//! `4e`, `ua2`, `wt1r`, `wt1a`) and JSON output, which carries the
//! compliance verdict and the failed rule summaries. An absent veraPDF
//! installation is reported by [`verapdf_available`] so callers can skip the
//! gate instead of failing.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{ModelError, Result};
use crate::render_pdf::PdfConformance;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Whether `verapdf` is available on `PATH` (probed via `verapdf --version`).
pub fn verapdf_available() -> bool {
    Command::new("verapdf")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The veraPDF validation flavour string for a conformance profile, or
/// `None` when no conformance claim is made.
pub fn flavour_for(conformance: PdfConformance) -> Option<&'static str> {
    match conformance {
        PdfConformance::None => None,
        PdfConformance::PdfA4 => Some("4"),
        PdfConformance::PdfA4f => Some("4f"),
        PdfConformance::PdfA4e => Some("4e"),
        PdfConformance::PdfUa2 => Some("ua2"),
        PdfConformance::WtpdfReuse => Some("wt1r"),
        PdfConformance::WtpdfAccessibility => Some("wt1a"),
    }
}

/// Result of validating one PDF file against a veraPDF validation flavour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeraPdfReport {
    /// Validation flavour passed to veraPDF (`4`, `4f`, `4e`, `ua2`, `wt1r`,
    /// `wt1a`, ...).
    pub flavour: String,
    /// Whether veraPDF declared the file compliant with the flavour.
    pub compliant: bool,
    /// Failed rule summaries, one per failed rule, formatted as
    /// `<clause> <test number> <description>`.
    pub failed_rules: Vec<String>,
    /// Captured stdout and stderr of the veraPDF invocation.
    pub output: String,
}

/// Validate a PDF file on disk against a veraPDF flavour.
///
/// veraPDF's JSON report is parsed for the compliance verdict and failed
/// rules; exit codes 0 (compliant) and 1 (non-compliant) are both accepted
/// as validation outcomes, while other exit codes or unparsable output are
/// reported as errors.
pub fn validate_file(path: &Path, flavour: &str) -> Result<VeraPdfReport> {
    let output = Command::new("verapdf")
        .args(["-f", flavour, "--format", "json"])
        .arg(path)
        .output()
        .map_err(|error| ModelError::Validation(format!("failed to run verapdf: {error}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let combined = match (stdout.is_empty(), stderr.is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout.clone(),
        (true, false) => stderr.clone(),
        (false, false) => format!("{stdout}\n{stderr}"),
    };
    let code = output.status.code();
    if !matches!(code, Some(0) | Some(1)) {
        return Err(ModelError::Validation(format!(
            "verapdf exited with code {code:?}: {combined}"
        )));
    }
    parse_report(flavour, &stdout, combined)
}

/// Validate PDF bytes against a veraPDF flavour by writing them to a unique
/// temporary file and running [`validate_file`]. The temporary file is
/// removed afterwards.
pub fn validate_bytes(bytes: &[u8], flavour: &str) -> Result<VeraPdfReport> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "arrolio-verapdf-{}-{nanos}-{counter}-{flavour}.pdf",
        std::process::id()
    ));
    std::fs::write(&path, bytes).map_err(|error| {
        ModelError::Validation(format!(
            "failed to write verapdf input {}: {error}",
            path.display()
        ))
    })?;
    let report = validate_file(&path, flavour);
    let _ = std::fs::remove_file(&path);
    report
}

fn parse_report(flavour: &str, stdout: &str, output: String) -> Result<VeraPdfReport> {
    let value: serde_json::Value = serde_json::from_str(stdout).map_err(|error| {
        ModelError::Validation(format!(
            "verapdf output is not valid JSON ({error}): {output}"
        ))
    })?;
    let job = value
        .get("report")
        .and_then(|report| report.get("jobs"))
        .and_then(|jobs| jobs.get(0))
        .ok_or_else(|| ModelError::Validation(format!("verapdf report has no jobs: {output}")))?;
    let result = job
        .get("validationResult")
        .and_then(|results| results.get(0))
        .ok_or_else(|| {
            ModelError::Validation(format!("verapdf job has no validation result: {output}"))
        })?;
    let compliant = result
        .get("compliant")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| {
            ModelError::Validation(format!(
                "verapdf validation result has no compliant flag: {output}"
            ))
        })?;
    let mut failed_rules = Vec::new();
    if let Some(rules) = result
        .get("details")
        .and_then(|details| details.get("ruleSummaries"))
        .and_then(serde_json::Value::as_array)
    {
        for rule in rules {
            if rule.get("ruleStatus").and_then(serde_json::Value::as_str) != Some("FAILED") {
                continue;
            }
            let clause = rule
                .get("clause")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?");
            let test_number = rule
                .get("testNumber")
                .and_then(serde_json::Value::as_u64)
                .map_or_else(|| "?".to_string(), |number| number.to_string());
            let description = rule
                .get("description")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            failed_rules.push(format!("{clause} {test_number} {description}"));
        }
    }
    Ok(VeraPdfReport {
        flavour: flavour.to_string(),
        compliant,
        failed_rules,
        output,
    })
}
