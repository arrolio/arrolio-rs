//! Schema envelope constants shared by every model document.
//!
//! The envelope is `{ "schema": "arrolio.<model>", "schema_version": "0.1.0" }`.
//! Migration policy mirrors `schemas/README.md` in arrolio/arrolio:
//! same-major versions are compatible (minor/patch releases are additive and
//! consumers tolerate unknown optional properties), while a different major
//! version is rejected instead of being guessed at.

use crate::error::{ModelError, Result};

/// Current schema version of every model document.
pub const SCHEMA_VERSION: &str = "0.1.0";

pub const CONTENT_SCHEMA: &str = "arrolio.content";
pub const LAYOUTSPEC_SCHEMA: &str = "arrolio.layoutspec";
pub const PSM_SCHEMA: &str = "arrolio.psm";
pub const PPS_SCHEMA: &str = "arrolio.pps";
pub const DIAGNOSTICS_SCHEMA: &str = "arrolio.diagnostics";

/// Every published model schema id.
pub const KNOWN_SCHEMAS: [&str; 5] = [
    CONTENT_SCHEMA,
    LAYOUTSPEC_SCHEMA,
    PSM_SCHEMA,
    PPS_SCHEMA,
    DIAGNOSTICS_SCHEMA,
];

pub fn schema_version() -> String {
    SCHEMA_VERSION.to_string()
}

pub fn content_schema() -> String {
    CONTENT_SCHEMA.to_string()
}

pub fn layoutspec_schema() -> String {
    LAYOUTSPEC_SCHEMA.to_string()
}

pub fn psm_schema() -> String {
    PSM_SCHEMA.to_string()
}

pub fn pps_schema() -> String {
    PPS_SCHEMA.to_string()
}

pub fn diagnostics_schema() -> String {
    DIAGNOSTICS_SCHEMA.to_string()
}

/// Validate a document envelope (`schema` + `schema_version`).
///
/// The `schema` must be one of the published model schema ids. The version
/// must be a three-part numeric SemVer string whose major version matches
/// [`SCHEMA_VERSION`]'s major version: same-major minor/patch differences are
/// accepted (additive, forward-compatible), a different major is rejected
/// (`schemas/README.md`: "Reject, never guess").
pub fn validate(schema: impl AsRef<str>, schema_version: impl AsRef<str>) -> Result<()> {
    let schema = schema.as_ref();
    let schema_version = schema_version.as_ref();
    if !KNOWN_SCHEMAS.contains(&schema) {
        return Err(ModelError::UnknownSchema(schema.to_string()));
    }
    validate_version(schema_version)
}

/// Validate that `schema` names `expected` and that the version is supported.
pub fn validate_model(
    expected: impl AsRef<str>,
    schema: impl AsRef<str>,
    schema_version: impl AsRef<str>,
) -> Result<()> {
    let expected = expected.as_ref();
    let schema = schema.as_ref();
    if schema != expected {
        return Err(ModelError::SchemaMismatch {
            expected: expected.to_string(),
            found: schema.to_string(),
        });
    }
    validate(schema, schema_version)
}

fn validate_version(version: &str) -> Result<()> {
    let Some((major, _, _)) = parse_semver(version) else {
        return Err(ModelError::MalformedSchemaVersion(version.to_string()));
    };
    let supported_major = parse_semver(SCHEMA_VERSION).map_or(0, |(major, _, _)| major);
    if major != supported_major {
        return Err(ModelError::UnsupportedSchemaVersion {
            found: version.to_string(),
            supported: SCHEMA_VERSION.to_string(),
        });
    }
    Ok(())
}

/// Parses a numeric `major.minor.patch` core, ignoring pre-release/build
/// suffixes.
fn parse_semver(version: &str) -> Option<(u32, u32, u32)> {
    let core = version.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// A document that carries the `schema` / `schema_version` envelope.
pub trait SchemaEnvelope {
    /// The schema id this model must carry.
    const EXPECTED_SCHEMA: &'static str;

    fn schema(&self) -> &str;
    fn schema_version(&self) -> &str;

    /// Validate the envelope against this model's schema id and the
    /// supported version range.
    fn validate_envelope(&self) -> Result<()> {
        validate_model(Self::EXPECTED_SCHEMA, self.schema(), self.schema_version())
    }
}
