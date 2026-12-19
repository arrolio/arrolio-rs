use std::collections::BTreeMap;
use std::fs;

use arrolio::font::{Manifest, Resolver};

fn temp_font(name: &str) -> String {
    let path = std::env::temp_dir().join(name);
    fs::write(&path, b"font").expect("temp font writes");
    path.to_string_lossy().into_owned()
}

#[test]
fn manifest_resolves_variants_and_follows_fallback_chain() {
    let mut variants = BTreeMap::new();
    variants.insert("regular".to_string(), "/fonts/body.ttf".to_string());
    variants.insert("bold".to_string(), "/fonts/body-bold.ttf".to_string());
    variants.insert("italic".to_string(), "/fonts/body-italic.ttf".to_string());
    variants.insert(
        "bold_italic".to_string(),
        "/fonts/body-bold-italic.ttf".to_string(),
    );
    let mut families = BTreeMap::new();
    families.insert("Body".to_string(), variants);
    let mut fallback_variants = BTreeMap::new();
    fallback_variants.insert("regular".to_string(), "/fonts/fallback.ttf".to_string());
    families.insert("Fallback".to_string(), fallback_variants);

    let manifest = Manifest::new(families, vec!["Fallback".to_string()]);
    assert_eq!(
        manifest.resolve("Body", "regular", "regular").as_deref(),
        Some("/fonts/body.ttf")
    );
    assert_eq!(
        manifest.resolve("Body", "bold", "regular").as_deref(),
        Some("/fonts/body-bold.ttf")
    );
    assert_eq!(
        manifest.resolve("Body", "regular", "italic").as_deref(),
        Some("/fonts/body-italic.ttf")
    );
    assert_eq!(
        manifest.resolve("Body", "bold", "italic").as_deref(),
        Some("/fonts/body-bold-italic.ttf")
    );
    assert_eq!(
        manifest.resolve("Missing", "regular", "regular").as_deref(),
        Some("/fonts/fallback.ttf")
    );
    assert_eq!(
        manifest.resolve("Missing", "bold", "regular").as_deref(),
        Some("/fonts/fallback.ttf")
    );
    assert_eq!(manifest.required_families().len(), 2);
    assert_eq!(manifest.path_for("Body"), Some("/fonts/body.ttf"));
}

#[test]
fn manifest_flattens_existing_paths_to_flat_map() {
    let regular = temp_font("arrolio-font-manifest-regular.ttf");
    let bold = temp_font("arrolio-font-manifest-bold.ttf");
    let mut variants = BTreeMap::new();
    variants.insert("regular".to_string(), regular.clone());
    variants.insert("bold".to_string(), bold.clone());
    variants.insert("italic".to_string(), "/does/not/exist.ttf".to_string());
    let mut families = BTreeMap::new();
    families.insert("Test".to_string(), variants);

    let manifest = Manifest::new(families, Vec::new());
    let flat = manifest.to_flat_paths();
    assert_eq!(flat.get("Test"), Some(&regular));
    assert_eq!(flat.get("Test Bold"), Some(&bold));
    assert!(!flat.contains_key("Test Italic"));

    let _ = fs::remove_file(regular);
    let _ = fs::remove_file(bold);
}

#[test]
fn resolver_uses_manifest_paths_font_paths_and_standard_14() {
    let font = temp_font("arrolio-font-resolver.ttf");
    let mut variants = BTreeMap::new();
    variants.insert("regular".to_string(), font.clone());
    let mut families = BTreeMap::new();
    families.insert("Body".to_string(), variants);
    let manifest = Manifest::new(families, Vec::new());

    let mut paths = BTreeMap::new();
    paths.insert("Extra".to_string(), font.clone());
    let mut resolver = Resolver::new(Some(manifest), paths, false);

    assert_eq!(resolver.resolve("Body"), Some(font.clone()));
    assert_eq!(resolver.resolve("Extra"), Some(font.clone()));
    assert_eq!(resolver.resolve("Helvetica"), Some("Helvetica".to_string()));
    assert_eq!(resolver.resolve("Nope"), None);
    assert_eq!(resolver.unresolved(), &["Nope".to_string()]);
    assert!(Resolver::standard_14("Times-Roman"));
    assert!(!Resolver::standard_14("Body"));

    let resolved = resolver.resolve_all().expect("lenient resolution");
    assert_eq!(resolved.get("Body"), Some(&Some(font.clone())));

    let _ = fs::remove_file(font);
}

#[test]
fn resolver_strict_mode_reports_unresolved_fonts() {
    let mut paths = BTreeMap::new();
    paths.insert("Missing".to_string(), "/no/such/font.ttf".to_string());
    let mut resolver = Resolver::new(None, paths, true);
    let error = resolver.resolve_all().expect_err("strict mode fails");
    let message = error.to_string();
    assert!(message.contains("unresolved required fonts"));
}
