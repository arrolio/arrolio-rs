use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use arrolio::signature_config::{CertLevel, SignatureConfig};

fn hash_of(config: &SignatureConfig) -> u64 {
    let mut hasher = DefaultHasher::new();
    config.hash(&mut hasher);
    hasher.finish()
}

#[test]
fn defaults_to_form_fill_certification_level() {
    let config = SignatureConfig::new("keystore.p12", "secret");
    assert_eq!(config.keystore_path, "keystore.p12");
    assert_eq!(config.keystore_password, "secret");
    assert_eq!(config.cert_level, CertLevel::FormFill);
    assert_eq!(config.cert_level_code(), 2);
    assert_eq!(config.reason, None);
    assert_eq!(config.location, None);
    assert_eq!(config.name, None);
}

#[test]
fn cert_level_codes_and_names_match_the_pdf_levels() {
    assert_eq!(CertLevel::NoChanges.code(), 1);
    assert_eq!(CertLevel::FormFill.code(), 2);
    assert_eq!(CertLevel::Annotate.code(), 3);
    assert_eq!(CertLevel::NoChanges.name(), "no_changes");
    assert_eq!(CertLevel::FormFill.name(), "form_fill");
    assert_eq!(CertLevel::Annotate.name(), "annotate");

    assert_eq!(CertLevel::from_name("no_changes"), CertLevel::NoChanges);
    assert_eq!(CertLevel::from_name("form_fill"), CertLevel::FormFill);
    assert_eq!(CertLevel::from_name("annotate"), CertLevel::Annotate);
    // Unknown names fall back to form_fill (code 2), matching Ruby's
    // `CERT_LEVELS.fetch(@cert_level, 2)`.
    assert_eq!(CertLevel::from_name("unknown"), CertLevel::FormFill);
    assert_eq!(CertLevel::from_name("unknown").code(), 2);
    assert_eq!(CertLevel::default(), CertLevel::FormFill);

    let config = SignatureConfig::new("store", "pw").with_cert_level(CertLevel::Annotate);
    assert_eq!(config.cert_level_code(), 3);
    let config = SignatureConfig::new("store", "pw").with_cert_level(CertLevel::NoChanges);
    assert_eq!(config.cert_level_code(), 1);
}

#[test]
fn valid_requires_both_path_and_password() {
    assert!(SignatureConfig::new("keystore.p12", "secret").valid());
    assert!(!SignatureConfig::new("", "secret").valid());
    assert!(!SignatureConfig::new("keystore.p12", "").valid());
    assert!(!SignatureConfig::new("", "").valid());
}

#[test]
fn equality_and_hash_ignore_the_password_like_ruby() {
    let base = SignatureConfig::new("keystore.p12", "one")
        .with_cert_level(CertLevel::Annotate)
        .with_reason("Approved")
        .with_location("Geneva")
        .with_name("Alice");
    let same = SignatureConfig::new("keystore.p12", "different")
        .with_cert_level(CertLevel::Annotate)
        .with_reason("Approved")
        .with_location("Geneva")
        .with_name("Alice");
    assert_eq!(base, same);
    assert_eq!(hash_of(&base), hash_of(&same));

    assert_ne!(base, base.clone().with_cert_level(CertLevel::FormFill));
    assert_ne!(base, base.clone().with_reason("Rejected"));
    assert_ne!(base, base.clone().with_location("Paris"));
    assert_ne!(base, base.clone().with_name("Bob"));
    assert_ne!(base, SignatureConfig::new("other.p12", "one"));
}
