//! Antenna House Formatter (`axf:*`) compatibility catalog and typed value
//! helpers.
//!
//! The catalog is the published compatibility matrix source of truth
//! (`data/axf-extensions.json`): every recognized `axf:*` extension carries a
//! kind (property/element), category, status and rationale. The FO front end
//! maps `mapped` extensions to model fields, preserves `preserved`
//! extensions as typed `axf_*` model extras, and emits a typed `ARO-FO-003`
//! diagnostic naming the extension and rationale for `unsupported` ones —
//! no `axf:*` attribute or element is silently dropped.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Antenna House extension namespace URI.
pub const AXF_NAMESPACE: &str = "http://www.antennahouse.com/names/XSL/Extensions";

const CATALOG_JSON: &str = include_str!("../data/axf-extensions.json");

/// Registry identifier for the AXF compatibility catalog.
pub const REGISTRY: &str = "arrolio.axf-compat";

/// Whether an extension is an XSL-FO property or an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AxfKind {
    Property,
    Element,
}

/// Functional category of an AXF extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxfCategory {
    VerticalCjk,
    PageNumbering,
    Pagination,
    Typography,
    Forms,
    Pdf,
    Unsupported,
}

impl AxfCategory {
    /// Stable snake_case name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VerticalCjk => "vertical_cjk",
            Self::PageNumbering => "page_numbering",
            Self::Pagination => "pagination",
            Self::Typography => "typography",
            Self::Forms => "forms",
            Self::Pdf => "pdf",
            Self::Unsupported => "unsupported",
        }
    }
}

/// Compatibility status of an AXF extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AxfStatus {
    /// Mapped onto an active Arrolio model field or layout behavior.
    Mapped,
    /// Accepted losslessly into typed `axf_*` model extras (style or
    /// page-sequence data) for downstream consumers.
    Preserved,
    /// Recognized but not representable in the Arrolio model; emits a typed
    /// `ARO-FO-003` diagnostic carrying the rationale.
    Unsupported,
}

impl AxfStatus {
    /// Stable lowercase name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mapped => "mapped",
            Self::Preserved => "preserved",
            Self::Unsupported => "unsupported",
        }
    }
}

/// One catalog entry in the AXF compatibility matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AxfExtension {
    /// Qualified name, e.g. `axf:text-orientation`.
    pub name: String,
    /// Property or element.
    pub kind: AxfKind,
    /// Functional category.
    pub category: AxfCategory,
    /// Compatibility status.
    pub status: AxfStatus,
    /// Target model location (for mapped/preserved extensions).
    #[serde(default)]
    pub target: Option<String>,
    /// Why the extension has this status.
    pub rationale: String,
}

#[derive(Debug, Deserialize)]
struct CatalogFile {
    #[allow(dead_code)]
    registry: String,
    #[allow(dead_code)]
    version: String,
    #[allow(dead_code)]
    namespace: String,
    extensions: Vec<AxfExtension>,
}

static CATALOG: OnceLock<Result<Vec<AxfExtension>, String>> = OnceLock::new();

fn catalog_result() -> &'static Result<Vec<AxfExtension>, String> {
    CATALOG.get_or_init(|| {
        serde_json::from_str::<CatalogFile>(CATALOG_JSON)
            .map(|file| file.extensions)
            .map_err(|error| error.to_string())
    })
}

/// The full AXF compatibility catalog in name order.
pub fn catalog() -> &'static [AxfExtension] {
    match catalog_result() {
        Ok(entries) => entries.as_slice(),
        Err(_) => &[],
    }
}

/// Embedded catalog parse error, if any (used by tests and diagnostics).
pub fn catalog_error() -> Option<&'static str> {
    match catalog_result() {
        Ok(_) => None,
        Err(error) => Some(error.as_str()),
    }
}

/// Looks up an extension by qualified name (`axf:<local>`).
pub fn lookup(name: &str) -> Option<&'static AxfExtension> {
    catalog().iter().find(|entry| entry.name == name)
}

/// Looks up an extension by local attribute/element name (`text-orientation`).
pub fn lookup_local(local: &str) -> Option<&'static AxfExtension> {
    catalog()
        .iter()
        .find(|entry| entry.name.strip_prefix("axf:") == Some(local))
}

/// Whether `key` is an `axf:`-prefixed attribute or element name.
pub fn is_axf(name: &str) -> bool {
    name.starts_with("axf:")
}

/// Converts an `axf:<local>` property name to the model extra key
/// (`axf_<local_with_underscores>`).
pub fn extra_key(local: &str) -> String {
    format!("axf_{}", local.replace('-', "_"))
}

/// Splits a whitespace-separated AXF keyword value into normalized lowercase
/// tokens.
pub fn parse_tokens(raw: &str) -> Vec<String> {
    raw.split_whitespace()
        .map(|token| {
            token
                .trim_matches('"')
                .trim_matches('\'')
                .to_ascii_lowercase()
        })
        .filter(|token| !token.is_empty())
        .collect()
}

const BOOLEAN_PROPERTIES: &[&str] = &[
    "reverse-page-number",
    "reverse-page",
    "physical-page-number",
    "suppress-duplicate-page-number",
    "merge-sequential-page-numbers",
    "avoid-widow-word",
    "avoid-widow-words",
    "avoid-widow-words-cjk-punctuation",
    "justify-nbsp",
    "indent-here",
    "baseline-grid",
    "repeat-cell-content-at-break",
    "auto-letter-spacing",
    "normalize",
];

const TOKEN_PROPERTIES: &[&str] = &[
    "line-break",
    "punctuation-trim",
    "space-start-punctuation",
    "space-end-punctuation",
    "space-between-punctuation-and-digit",
    "space-between-digit-and-punctuation",
    "append-non-end-of-line-characters",
    "append-non-starter-characters",
    "except-non-end-of-line-characters",
    "except-non-starter-characters",
    "hanging-punctuation",
    "text-justify-trim",
    "text-emphasis-style",
    "text-emphasis-position",
    "text-underline-position",
    "vertical-underline-side",
    "word-break",
    "word-wrap",
    "number-transform",
    "number-type",
    "kansuji-style",
    "quotetype",
    "soft-hyphen-treatment",
    "line-number-position",
    "baseline-block-snap",
    "ligature-mode",
    "font-feature-settings",
    "overflow",
    "overflow-condense",
    "float-move",
    "float-reference",
    "float-wrap",
    "tab-align",
    "tab-treatment",
    "text-align-first",
    "text-treat-as",
    "letter-spacing-side",
];

/// Converts an AXF attribute value to a typed JSON value: booleans for
/// boolean properties, token arrays for keyword-list properties, and trimmed
/// strings otherwise.
pub fn typed_value(local: &str, raw: &str) -> Value {
    let trimmed = raw.trim();
    if BOOLEAN_PROPERTIES.contains(&local) {
        return match trimmed.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Value::Bool(true),
            "false" | "0" | "no" => Value::Bool(false),
            _ => Value::String(trimmed.to_string()),
        };
    }
    if TOKEN_PROPERTIES.contains(&local) {
        let tokens = parse_tokens(trimmed);
        if tokens.len() == 1 {
            return Value::String(tokens[0].clone());
        }
        return Value::Array(tokens.into_iter().map(Value::String).collect());
    }
    Value::String(trimmed.to_string())
}

/// Diagnostic message for an unsupported or unknown AXF extension, including
/// category and rationale from the catalog when present.
pub fn unsupported_message(qualified: &str, entry: Option<&AxfExtension>) -> String {
    match entry {
        Some(extension) => format!(
            "Unsupported AXF extension {qualified} ({}, {}): {}",
            extension.category.as_str(),
            extension.status.as_str(),
            extension.rationale
        ),
        None => format!("Unknown AXF extension {qualified} (not in the AXF compatibility catalog)"),
    }
}
