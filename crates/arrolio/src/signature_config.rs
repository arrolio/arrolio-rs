//! PDF digital-signature configuration mirroring Ruby
//! `Arrolio::Renderer::SignatureConfig`.
//!
//! Carries the keystore path, password and certification level. The
//! renderer applies the signature as a post-processing step using an
//! external signing tool.
//!
//! Certification levels (PDF 1.7 §12.8.2.2):
//! * [`CertLevel::NoChanges`] — no changes permitted after signing (1).
//! * [`CertLevel::FormFill`] — form filling and signing permitted (2).
//! * [`CertLevel::Annotate`] — annotations plus form fill and signing (3).

use std::hash::{Hash, Hasher};

/// PDF certification level, defaulting to [`CertLevel::FormFill`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CertLevel {
    NoChanges,
    #[default]
    FormFill,
    Annotate,
}

impl CertLevel {
    /// Parses a Ruby symbol/string name (`no_changes`, `form_fill`,
    /// `annotate`). Unknown names fall back to [`CertLevel::FormFill`],
    /// mirroring `CERT_LEVELS.fetch(cert_level, 2)`.
    pub fn from_name(name: &str) -> Self {
        match name.trim() {
            "no_changes" => CertLevel::NoChanges,
            "annotate" => CertLevel::Annotate,
            _ => CertLevel::FormFill,
        }
    }

    /// The canonical Ruby name of the level.
    pub fn name(self) -> &'static str {
        match self {
            CertLevel::NoChanges => "no_changes",
            CertLevel::FormFill => "form_fill",
            CertLevel::Annotate => "annotate",
        }
    }

    /// The PDF certification-level code: 1, 2 or 3.
    pub fn code(self) -> i64 {
        match self {
            CertLevel::NoChanges => 1,
            CertLevel::FormFill => 2,
            CertLevel::Annotate => 3,
        }
    }
}

/// Configuration for PDF digital signatures.
#[derive(Debug, Clone)]
pub struct SignatureConfig {
    pub keystore_path: String,
    pub keystore_password: String,
    pub cert_level: CertLevel,
    pub reason: Option<String>,
    pub location: Option<String>,
    pub name: Option<String>,
}

impl SignatureConfig {
    /// Builds a configuration defaulting `cert_level` to
    /// [`CertLevel::FormFill`] and leaving reason/location/name unset.
    pub fn new(keystore_path: impl Into<String>, keystore_password: impl Into<String>) -> Self {
        Self {
            keystore_path: keystore_path.into(),
            keystore_password: keystore_password.into(),
            cert_level: CertLevel::FormFill,
            reason: None,
            location: None,
            name: None,
        }
    }

    pub fn with_cert_level(mut self, cert_level: CertLevel) -> Self {
        self.cert_level = cert_level;
        self
    }

    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    pub fn with_location(mut self, location: impl Into<String>) -> Self {
        self.location = Some(location.into());
        self
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// PDF certification-level code for the configured level.
    pub fn cert_level_code(&self) -> i64 {
        self.cert_level.code()
    }

    /// Whether both the keystore path and password are non-empty.
    pub fn valid(&self) -> bool {
        !self.keystore_path.is_empty() && !self.keystore_password.is_empty()
    }
}

/// Equality mirrors Ruby `SignatureConfig#==`: the password is
/// deliberately excluded, comparing only path, level, reason, location and
/// name.
impl PartialEq for SignatureConfig {
    fn eq(&self, other: &Self) -> bool {
        self.keystore_path == other.keystore_path
            && self.cert_level == other.cert_level
            && self.reason == other.reason
            && self.location == other.location
            && self.name == other.name
    }
}

impl Eq for SignatureConfig {}

impl Hash for SignatureConfig {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.keystore_path.hash(state);
        self.cert_level.hash(state);
        self.reason.hash(state);
        self.location.hash(state);
        self.name.hash(state);
    }
}
