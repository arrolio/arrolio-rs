//! Diagnostics: the loss ledger and the shared stable code registry.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::envelope::DIAGNOSTICS_SCHEMA;
use crate::error::{ModelError, Result};

const REGISTRY_JSON: &str = include_str!("../data/diagnostic-codes.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiagnosticStage {
    Content,
    Layoutspec,
    Engine,
    Psm,
    Pps,
    Renderer,
    FrontendFo,
    FrontendCss,
    FrontendIdml,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DiagnosticSource {
    Text(String),
    Structured(DiagnosticSourceObject),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DiagnosticSourceObject {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<DiagnosticStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    #[serde(deserialize_with = "deserialize_code")]
    pub code: String,
    pub severity: Severity,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<DiagnosticSource>,
}

impl Diagnostic {
    /// Construct a diagnostic, validating the code against the registry.
    pub fn new(
        code: impl Into<String>,
        severity: Severity,
        message: impl Into<String>,
    ) -> Result<Self> {
        let code = code.into();
        validate_code(&code)?;
        Ok(Self {
            code,
            severity,
            message: message.into(),
            source: None,
        })
    }

    pub fn with_source(mut self, source: DiagnosticSource) -> Self {
        self.source = Some(source);
        self
    }
}

fn deserialize_code<'de, D>(deserializer: D) -> std::result::Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let code = String::deserialize(deserializer)?;
    validate_code(&code).map_err(serde::de::Error::custom)?;
    Ok(code)
}

/// `^ARO-[A-Z]+-[0-9]{3}$`
pub fn is_code_format(code: &str) -> bool {
    let Some(rest) = code.strip_prefix("ARO-") else {
        return false;
    };
    let Some((stage, digits)) = rest.rsplit_once('-') else {
        return false;
    };
    !stage.is_empty()
        && stage.bytes().all(|b| b.is_ascii_uppercase())
        && digits.len() == 3
        && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Validate that a code is well-formed and present in the shared registry.
pub fn validate_code(code: &str) -> Result<()> {
    if !is_code_format(code) {
        return Err(ModelError::InvalidDiagnosticCode(code.to_string()));
    }
    if !DiagnosticCodeRegistry::builtin().is_known(code) {
        return Err(ModelError::UnknownDiagnosticCode(code.to_string()));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticCodeEntry {
    pub severity: Severity,
    pub stage: DiagnosticStage,
    pub summary: String,
    #[serde(default)]
    pub docs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticCodeRegistry {
    pub registry: String,
    pub version: String,
    pub code_pattern: String,
    #[serde(default)]
    pub design_base: Option<String>,
    pub codes: BTreeMap<String, DiagnosticCodeEntry>,
}

impl DiagnosticCodeRegistry {
    pub fn builtin() -> &'static Self {
        static REGISTRY: OnceLock<DiagnosticCodeRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            serde_json::from_str(REGISTRY_JSON).expect("embedded diagnostic-codes.json is valid")
        })
    }

    pub fn is_known(&self, code: &str) -> bool {
        self.codes.contains_key(code)
    }

    pub fn get(&self, code: &str) -> Option<&DiagnosticCodeEntry> {
        self.codes.get(code)
    }

    pub fn codes(&self) -> impl Iterator<Item = (&String, &DiagnosticCodeEntry)> {
        self.codes.iter()
    }
}

/// The diagnostics.json artifact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticsDocument {
    #[serde(default = "crate::envelope::diagnostics_schema")]
    pub schema: String,
    #[serde(default = "crate::envelope::schema_version")]
    pub schema_version: String,
    pub diagnostics: Vec<Diagnostic>,
}

impl Default for DiagnosticsDocument {
    fn default() -> Self {
        Self {
            schema: DIAGNOSTICS_SCHEMA.to_string(),
            schema_version: crate::envelope::SCHEMA_VERSION.to_string(),
            diagnostics: Vec::new(),
        }
    }
}

impl DiagnosticsDocument {
    /// Build a `diagnostics.json` document from a list of diagnostics.
    pub fn from_diagnostics(diagnostics: Vec<Diagnostic>) -> Self {
        Self {
            diagnostics,
            ..Self::default()
        }
    }

    /// Validate the envelope against the diagnostics schema and supported
    /// version range.
    pub fn validate_envelope(&self) -> Result<()> {
        <Self as crate::envelope::SchemaEnvelope>::validate_envelope(self)
    }

    /// Render the artifact as canonical (sorted-key) pretty JSON.
    pub fn to_canonical_json(&self) -> Result<String> {
        crate::canonical::canonical_json(self)
    }

    /// Render the artifact as canonical (sorted-key) compact JSON.
    pub fn to_canonical_compact_json(&self) -> Result<String> {
        crate::canonical::canonical_compact_json(self)
    }
}

impl crate::envelope::SchemaEnvelope for DiagnosticsDocument {
    const EXPECTED_SCHEMA: &'static str = DIAGNOSTICS_SCHEMA;

    fn schema(&self) -> &str {
        &self.schema
    }

    fn schema_version(&self) -> &str {
        &self.schema_version
    }
}
