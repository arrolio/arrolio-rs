use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use arrolio::asset_resolver::AssetResolver;

fn temp_base(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "arrolio-asset-{}-{nanos}-{label}",
        std::process::id()
    ))
}

#[test]
fn passes_through_absolute_paths_and_urls() {
    let resolver = AssetResolver::new(Vec::<String>::new());
    assert_eq!(resolver.resolve("/abs/img.png"), "/abs/img.png");
    assert_eq!(
        resolver.resolve("https://example.com/a.png"),
        "https://example.com/a.png"
    );
    assert_eq!(
        resolver.resolve("http://example.com/a.png"),
        "http://example.com/a.png"
    );
    assert_eq!(resolver.resolve_optional(None), None);
    assert_eq!(resolver.resolve_optional(Some("")), Some(String::new()));
    assert_eq!(resolver.resolve(""), "");
}

#[test]
fn resolves_a_relative_source_against_the_first_base_dir_that_has_it() {
    let base = temp_base("resolve");
    let dir_a = base.join("a");
    let dir_b = base.join("b");
    fs::create_dir_all(&dir_a).expect("create dir a");
    fs::create_dir_all(&dir_b).expect("create dir b");
    let fig = dir_b.join("fig.png");
    fs::write(&fig, "x").expect("write fig");

    let resolver = AssetResolver::new(vec![
        dir_a.to_string_lossy().into_owned(),
        dir_b.to_string_lossy().into_owned(),
    ]);
    assert_eq!(
        resolver.resolve("fig.png"),
        fig.to_string_lossy().into_owned()
    );

    let _ = fs::remove_file(&fig);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn falls_back_to_the_source_when_no_base_dir_has_it() {
    let resolver = AssetResolver::new(Vec::<String>::new());
    assert_eq!(resolver.resolve("missing.png"), "missing.png");
}

#[test]
fn derives_base_dirs_from_the_input_path_plus_extras() {
    let doc_dir = std::env::temp_dir().join("arrolio-asset-resolver-doc");
    let input = doc_dir.join("input.xml");
    let extra_dir = std::env::temp_dir().join("arrolio-asset-resolver-assets");
    let extra = extra_dir.to_string_lossy().into_owned();
    let resolver =
        AssetResolver::from_input_path(Some(input.to_string_lossy().as_ref()), &[extra.as_str()]);
    assert_eq!(
        resolver.base_dirs(),
        &[
            doc_dir.to_string_lossy().into_owned(),
            extra_dir.to_string_lossy().into_owned()
        ]
    );
    assert_eq!(resolver.resolve("/abs/img.png"), "/abs/img.png");
}

#[test]
fn skips_the_input_dir_when_the_input_path_is_nil() {
    let extra = std::env::temp_dir()
        .join("arrolio-asset-resolver-assets-only")
        .to_string_lossy()
        .into_owned();
    let resolver = AssetResolver::from_input_path(None, &[extra.as_str()]);
    assert_eq!(resolver.base_dirs(), &[extra]);
}
