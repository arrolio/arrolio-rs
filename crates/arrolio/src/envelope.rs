//! Schema envelope constants shared by every model document.
//!
//! The envelope is `{ "schema": "arrolio.<model>", "schema_version": "0.1.0" }`.
//! Migration policy mirrors `schemas/README.md` in arrolio/arrolio.

/// Current schema version of every model document.
pub const SCHEMA_VERSION: &str = "0.1.0";

pub const CONTENT_SCHEMA: &str = "arrolio.content";
pub const LAYOUTSPEC_SCHEMA: &str = "arrolio.layoutspec";
pub const PSM_SCHEMA: &str = "arrolio.psm";
pub const PPS_SCHEMA: &str = "arrolio.pps";
pub const DIAGNOSTICS_SCHEMA: &str = "arrolio.diagnostics";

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

/// A document that carries the `schema` / `schema_version` envelope.
pub trait SchemaEnvelope {
    fn schema(&self) -> &str;
    fn schema_version(&self) -> &str;
}
