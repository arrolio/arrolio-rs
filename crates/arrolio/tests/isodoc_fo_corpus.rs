//! Isodoc XSL-FO corpus coverage gate (design 08 / 11).
//!
//! Every `*.fo.xml` document emitted by isodoc in the local collection
//! output must compile through the FO front end with zero `ARO-FO-*`
//! diagnostics: the front-end vocabulary covers the isodoc FO output.
//!
//! The directory defaults to the local mn-samples collection output and
//! can be overridden with `ARROLIO_ISODOC_FO_DIR`. When the directory is
//! absent (CI without the sample corpus) the test prints a skip message
//! and returns early.

use std::fs;
use std::path::{Path, PathBuf};

fn corpus_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ARROLIO_ISODOC_FO_DIR") {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    Some(home.join("src/mn/mn-samples-oiml/_site/documents/collection-output"))
}

fn fo_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| {
                    path.is_file()
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.ends_with(".fo.xml"))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

#[test]
fn isodoc_fo_corpus_compiles_without_diagnostics() {
    let Some(dir) = corpus_dir() else {
        println!("isodoc FO corpus: skipping — no corpus directory");
        return;
    };
    if !dir.is_dir() {
        println!(
            "isodoc FO corpus: skipping — directory not found at {}",
            dir.display()
        );
        return;
    }
    let files = fo_files(&dir);
    if files.is_empty() {
        println!(
            "isodoc FO corpus: skipping — no *.fo.xml files in {}",
            dir.display()
        );
        return;
    }
    for path in &files {
        let xml = fs::read_to_string(path).expect("read isodoc FO document");
        let compiled = arrolio::fo::compile(&xml).expect("isodoc FO compiles");
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?");
        assert!(
            compiled.diagnostics.is_empty(),
            "{name}: expected zero diagnostics, got {:#?}",
            compiled
                .diagnostics
                .iter()
                .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
                .collect::<Vec<_>>()
        );
        assert!(
            !compiled.flowables.is_empty(),
            "{name}: expected compiled flowables"
        );
        assert!(
            !compiled.layout_spec.page_masters.is_empty(),
            "{name}: expected page masters"
        );
        println!(
            "isodoc FO coverage: {name} → {} top-level flowables, {} page masters, 0 diagnostics",
            compiled.flowables.len(),
            compiled.layout_spec.page_masters.len()
        );
    }
}
