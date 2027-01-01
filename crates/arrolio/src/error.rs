use thiserror::Error;

/// Errors raised at model boundaries.
#[derive(Debug, Error)]
pub enum ModelError {
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unknown diagnostic code: {0}")]
    UnknownDiagnosticCode(String),
    #[error("invalid diagnostic code format: {0}")]
    InvalidDiagnosticCode(String),
    #[error("unknown schema id: {0}")]
    UnknownSchema(String),
    #[error("schema mismatch: expected {expected}, found {found}")]
    SchemaMismatch { expected: String, found: String },
    #[error("malformed schema version: {0}")]
    MalformedSchemaVersion(String),
    #[error("unsupported schema version {found} (supported version: {supported})")]
    UnsupportedSchemaVersion { found: String, supported: String },
    #[error("invalid selector: {0}")]
    InvalidSelector(String),
    #[error("invalid flow: {0}")]
    InvalidFlow(String),
    /// Render failure (Ruby `Arrolio::RenderError`), e.g. strict-mode
    /// missing font files.
    #[error("{message}")]
    Render {
        message: String,
        missing_fonts: Vec<(String, String)>,
    },
    #[error("validation failed: {0}")]
    Validation(String),
    /// Flavor manifest/configuration failure (Ruby `Arrolio::FlavorError`).
    #[error("{message}")]
    Flavor {
        message: String,
        flavor_dir: Option<String>,
        manifest_path: Option<String>,
        missing_fields: Vec<String>,
        missing_role: Option<String>,
    },
    #[error("language error at {line}:{column}: {message}")]
    Language {
        line: usize,
        column: usize,
        message: String,
    },
    #[error("pdf error: {0}")]
    Pdf(#[from] eikogram_pdf::Error),
    /// Malformed or unsupported ZIP archive (package container).
    #[error("zip error: {0}")]
    Zip(String),
    /// Streaming layout protocol or state-machine error.
    #[error("stream error: {0}")]
    Stream(String),
    /// Streaming layout bound exceeded (events, flowables, deferred items, line size).
    #[error("stream limit exceeded: {0}")]
    StreamLimit(String),
}

pub type Result<T> = std::result::Result<T, ModelError>;
