//! OIML r060/1 parity gate.
//!
//! Runs the Rust config-driven pipeline on the OIML r060/1 presentation XML
//! with the OIML flavor, compares the rendered PDF against the mn2pdf
//! reference PDF (`harness::pdf_diff::PdfDiff`, plus `pixel_diff` when
//! `pdftoppm` is available), and compares the Rust-emitted PSM layout JSON
//! against the Ruby-emitted layout JSON oracle when that file exists.
//!
//! Paths may be overridden through environment variables:
//!
//! * `ARROLIO_OIML_FIXTURE` — presentation XML fixture;
//! * `ARROLIO_OIML_REFERENCE` — reference PDF (mn2pdf output);
//! * `ARROLIO_OIML_SOURCE_DIR` — source directory for images/assets;
//! * `ARROLIO_OIML_FLAVOR` — flavor directory (defaults to the OIML flavor
//!   fixture under `tests/fixtures/flavors/oiml`);
//! * `ARROLIO_OIML_ORACLE_LAYOUT` — Ruby-emitted layout JSON oracle;
//! * `ARROLIO_OIML_OUTPUT_DIR` — where the Rust layout JSON and PDF are
//!   written (defaults to `target/tmp/oiml_parity`);
//! * `ARROLIO_OIML_MIN_SIMILARITY` — gate threshold as a fraction
//!   (default `0.82`, raised from the initial `0.5` target after the
//!   parity round 3 fixes; override to compare against a different bar);
//! * `ARROLIO_OIML_SKIP_PIXEL_DIFF` — set to skip the raster comparison.
//!
//! When the local fixture or reference PDF is absent (for example on CI) the
//! test prints a skip message and returns early, so the suite stays green.
//!
//! Local run (the corpus is a metanorma/mn-samples-oiml build output, not a
//! repo fixture — the OIML flavor needs the fontist fonts and the rendered
//! `_site/` tree):
//!
//! ```sh
//! GITHUB_ENV=/tmp/gh-env bash .github/scripts/bootstrap-leptris.sh
//! set -a; . /tmp/gh-env; set +a   # LEPTRIS_LIB_PATH / DYLD_LIBRARY_PATH
//! cargo test --test oiml_parity -- --nocapture
//! ```
//!
//! Reference drift (ratified with issue #47): the committed mn2pdf v2.55
//! `_site` reference PDF predates the current presentation XML — its
//! page 28 bibliography lists only [1]–[5] plus a mangled [6] while the XML
//! has 12 entries, so page 28 is compared against a stale slice and the
//! `reference-valid` metric (pages 1–27) is reported separately.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use arrolio::canonical::canonical_value;
use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content_model::Metadata;
use arrolio::diagnostics::Diagnostic;
use arrolio::diff::diff_json;
use arrolio::facade;
use arrolio::harness::pdf_diff::{PageResult, PdfDiff};
use arrolio::harness::pixel_diff::{pdftoppm_available, PixelDiff};
use arrolio::harness::text_extractor::pdftotext_available;
use arrolio::pdf_round_trip;
use arrolio::render_pdf::RenderOptions;

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn fixture_path() -> PathBuf {
    env_path("ARROLIO_OIML_FIXTURE").unwrap_or_else(|| {
        home_dir().join("src/mn/mn-samples-oiml/_site/documents/r060/1/document.presentation.xml")
    })
}

fn reference_path() -> PathBuf {
    env_path("ARROLIO_OIML_REFERENCE").unwrap_or_else(|| {
        home_dir().join("src/mn/mn-samples-oiml/_site/documents/r060/1/document.pdf")
    })
}

fn source_dir() -> PathBuf {
    env_path("ARROLIO_OIML_SOURCE_DIR")
        .unwrap_or_else(|| home_dir().join("src/mn/mn-samples-oiml/sources/r060/1"))
}

fn flavor_dir() -> PathBuf {
    env_path("ARROLIO_OIML_FLAVOR").unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/flavors/oiml")
    })
}

fn oracle_layout_path() -> PathBuf {
    env_path("ARROLIO_OIML_ORACLE_LAYOUT")
        .unwrap_or_else(|| home_dir().join("src/arrolio/arrolio/tmp/oiml.layout.json"))
}

fn output_dir() -> PathBuf {
    env_path("ARROLIO_OIML_OUTPUT_DIR")
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("oiml_parity"))
}

fn min_similarity() -> f64 {
    match std::env::var("ARROLIO_OIML_MIN_SIMILARITY") {
        Ok(raw) => raw.trim().parse::<f64>().unwrap_or(0.82),
        Err(_) => 0.82,
    }
}

fn truncate(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max {
        let prefix: String = collapsed.chars().take(max).collect();
        format!("{prefix}\u{2026}")
    } else {
        collapsed
    }
}

fn summarize_diagnostics(label: &str, diagnostics: &[Diagnostic]) {
    if diagnostics.is_empty() {
        println!("{label}: 0");
        return;
    }
    let mut counts: BTreeMap<(String, &'static str), usize> = BTreeMap::new();
    for diagnostic in diagnostics {
        let severity = match diagnostic.severity {
            arrolio::diagnostics::Severity::Error => "error",
            arrolio::diagnostics::Severity::Warning => "warning",
            arrolio::diagnostics::Severity::Info => "info",
        };
        *counts
            .entry((diagnostic.code.clone(), severity))
            .or_insert(0) += 1;
    }
    println!("{label}: {} total", diagnostics.len());
    for ((code, severity), count) in &counts {
        println!("  {code} ({severity}) x{count}");
    }
    for diagnostic in diagnostics.iter().take(20) {
        println!(
            "  sample {code}: {}",
            truncate(&diagnostic.message, 140),
            code = diagnostic.code
        );
    }
}

fn print_pdf_diff(result: &arrolio::harness::pdf_diff::PdfDiffResult) {
    println!(
        "OIML parity: overall similarity {:.2}%",
        result.overall_similarity * 100.0
    );
    println!(
        "  pages: ours {}, reference {} (delta {:+})",
        result.ours_pages, result.theirs_pages, result.page_count_delta
    );
    if let Some(valid) = reference_valid_similarity(result) {
        println!(
            "  reference-valid pages (the reference is stale on page 28): avg similarity {:.2}%",
            valid * 100.0
        );
    }
    for page in &result.per_page {
        let pct = page.similarity * 100.0;
        let status = if page.similarity > 0.5 {
            "OK"
        } else if page.similarity > 0.1 {
            "PARTIAL"
        } else {
            "LOW"
        };
        println!(
            "  page {:>2}: {:5.1}% [{status}] (missing {}, extra {})",
            page.number,
            pct,
            page.missing.len(),
            page.extra.len()
        );
    }

    let mut worst: Vec<&PageResult> = result.per_page.iter().collect();
    worst.sort_by(|left, right| {
        left.similarity
            .partial_cmp(&right.similarity)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if !worst.is_empty() && worst[0].similarity < 0.95 {
        println!("  worst pages:");
        for page in worst.iter().take(5) {
            println!("    page {}: {:.1}%", page.number, page.similarity * 100.0);
            for text in page.missing.iter().take(2) {
                println!("      MISSING: {}", truncate(text, 100));
            }
            for text in page.extra.iter().take(2) {
                println!("      EXTRA:   {}", truncate(text, 100));
            }
        }
    }
    println!("  reference drift notes:");
    println!(
        "    page 28: the reference PDF bibliography lists only [1]-[5] plus a truncated [6], \
         while the source presentation XML has 12 bibliography entries; Rust follows the XML."
    );
}

/// The mn2pdf v2.55 reference PDF predates the presentation XML on its
/// bibliography page: page 28 lists 6 entries where the XML has 12. Similarity
/// over the pages whose reference text is authoritative (everything else).
fn reference_valid_similarity(result: &arrolio::harness::pdf_diff::PdfDiffResult) -> Option<f64> {
    const REFERENCE_DEFECTIVE_PAGE: usize = 28;
    let valid: Vec<&PageResult> = result
        .per_page
        .iter()
        .filter(|page| page.number != REFERENCE_DEFECTIVE_PAGE)
        .collect();
    if valid.is_empty() {
        return None;
    }
    Some(valid.iter().map(|page| page.similarity).sum::<f64>() / valid.len() as f64)
}

fn print_pixel_diff(ours: &Path, reference: &Path) {
    if std::env::var_os("ARROLIO_OIML_SKIP_PIXEL_DIFF").is_some() {
        println!("OIML pixel diff: skipped (ARROLIO_OIML_SKIP_PIXEL_DIFF set)");
        return;
    }
    if !pdftoppm_available() {
        println!("OIML pixel diff: skipped (pdftoppm not available on PATH)");
        return;
    }
    let result = PixelDiff::new(
        ours.to_string_lossy().into_owned(),
        reference.to_string_lossy().into_owned(),
    )
    .with_dpi(72)
    .call();
    println!(
        "OIML pixel diff (72 dpi): overall {:.2}% (ours {} pages, reference {} pages)",
        result.overall_similarity * 100.0,
        result.ours_pages,
        result.theirs_pages
    );
}

fn print_reference_round_trip(reference: &Path, output_dir: &Path) {
    let bytes = fs::read(reference).expect("read OIML reference PDF");
    let round_tripped = pdf_round_trip::round_trip(&bytes).expect("OIML reference PDF round-trips");
    let path = output_dir.join("oiml-reference-roundtrip.pdf");
    fs::write(&path, &round_tripped).expect("write round-tripped reference PDF");
    let result = PdfDiff::new(
        path.to_string_lossy().into_owned(),
        reference.to_string_lossy().into_owned(),
    )
    .call();
    println!(
        "OIML reference round-trip: overall similarity {:.2}% ({} vs {} pages)",
        result.overall_similarity * 100.0,
        result.ours_pages,
        result.theirs_pages
    );
    assert_eq!(
        result.overall_similarity, 1.0,
        "round-tripped reference PDF must preserve extracted text"
    );
    if std::env::var_os("ARROLIO_OIML_SKIP_PIXEL_DIFF").is_none() && pdftoppm_available() {
        let pixel = PixelDiff::new(
            path.to_string_lossy().into_owned(),
            reference.to_string_lossy().into_owned(),
        )
        .with_dpi(72)
        .call();
        println!(
            "OIML reference round-trip pixel diff (72 dpi): overall {:.2}%",
            pixel.overall_similarity * 100.0
        );
        assert_eq!(
            pixel.overall_similarity, 1.0,
            "round-tripped reference PDF must preserve rendered pages"
        );
    }
}

fn value_preview(value: Option<&Value>) -> String {
    match value {
        Some(value) => truncate(&value.to_string(), 80),
        None => "null".to_string(),
    }
}

fn compare_layout_json(rust_layout_json: &str, oracle_path: &Path) {
    if !oracle_path.is_file() {
        println!(
            "OIML layout.json diff: skipped (Ruby oracle not found at {})",
            oracle_path.display()
        );
        return;
    }
    let oracle_text = match fs::read_to_string(oracle_path) {
        Ok(text) => text,
        Err(error) => {
            println!(
                "OIML layout.json diff: skipped (cannot read {}: {error})",
                oracle_path.display()
            );
            return;
        }
    };
    let expected: Value = match serde_json::from_str(&oracle_text) {
        Ok(value) => value,
        Err(error) => {
            println!("OIML layout.json diff: skipped (oracle is not valid JSON: {error})");
            return;
        }
    };
    let actual: Value = match serde_json::from_str(rust_layout_json) {
        Ok(value) => value,
        Err(error) => panic!("Rust layout JSON is not valid JSON: {error}"),
    };
    let expected = canonical_value(&expected).expect("oracle layout canonicalizes");
    let actual = canonical_value(&actual).expect("Rust layout canonicalizes");

    let oracle_pages = expected
        .get("pages")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let rust_pages = actual
        .get("pages")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let bytes = fs::metadata(oracle_path).map(|m| m.len()).unwrap_or(0);
    let age_hours = fs::metadata(oracle_path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .map(|duration| duration.as_secs() / 3600)
        .unwrap_or(0);
    println!(
        "OIML layout.json oracle: {} ({} bytes, {} pages, modified ~{}h ago)",
        oracle_path.display(),
        bytes,
        oracle_pages,
        age_hours
    );

    let report = diff_json(&expected, &actual);
    println!(
        "OIML layout.json diff: {} difference(s) (ours {} pages, oracle {} pages)",
        report.differences.len(),
        rust_pages,
        oracle_pages
    );

    let mut categories: BTreeMap<String, usize> = BTreeMap::new();
    for difference in &report.differences {
        let parts: Vec<&str> = difference
            .path
            .split('/')
            .map(|part| {
                if !part.is_empty() && part.chars().all(|character| character.is_ascii_digit()) {
                    "*"
                } else {
                    part
                }
            })
            .collect();
        let category = parts.join("/");
        *categories.entry(category).or_insert(0) += 1;
    }
    let mut ranked: Vec<(String, usize)> = categories.into_iter().collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    println!("  top difference categories:");
    for (category, count) in ranked.iter().take(8) {
        println!("    {category}: {count}");
    }
    println!("  first differences (path, expected -> actual):");
    for difference in report.differences.iter().take(15) {
        println!(
            "    {} {}: {} -> {}",
            difference.kind.as_str(),
            difference.path,
            value_preview(difference.expected.as_ref()),
            value_preview(difference.actual.as_ref())
        );
    }
}

#[test]
fn oiml_r060_1_parity_gate() {
    let fixture = fixture_path();
    let reference = reference_path();
    let source = source_dir();
    let flavor = flavor_dir();

    let missing: Vec<(&str, &Path)> = [
        ("fixture", fixture.as_path()),
        ("reference PDF", reference.as_path()),
        ("flavor directory", flavor.as_path()),
    ]
    .into_iter()
    .filter(|(_, path)| !path.exists())
    .collect();
    if !missing.is_empty() {
        println!("OIML parity: skipping — local fixtures not found:");
        for (label, path) in missing {
            println!("  {label}: {}", path.display());
        }
        return;
    }
    if !pdftotext_available() {
        println!("OIML parity: skipping — pdftotext is not available on PATH");
        return;
    }

    let output_dir = output_dir();
    fs::create_dir_all(&output_dir).expect("create OIML parity output directory");
    let layout_path = output_dir.join("oiml.layout.json");
    let pdf_path = output_dir.join("oiml.pdf");

    println!("OIML parity:");
    println!("  fixture:   {}", fixture.display());
    println!("  reference: {}", reference.display());
    println!("  flavor:    {}", flavor.display());

    let xml = fs::read_to_string(&fixture).expect("read OIML presentation XML");
    let pipeline = ConfigDrivenPipeline::new(&flavor)
        .expect("OIML flavor loads")
        .with_input_path(fixture.to_string_lossy().into_owned())
        .with_extra_image_dirs([source.to_string_lossy().into_owned()]);
    let metadata = Metadata::new();

    let layout = facade::layout_flavor(&xml, &pipeline, &metadata)
        .expect("Rust pipeline lays out the OIML fixture");
    let layout_json = layout.layout_json().expect("serialize Rust layout JSON");
    fs::write(&layout_path, &layout_json).expect("write Rust layout JSON");
    let boxed: usize = layout
        .psm
        .pages
        .iter()
        .flat_map(|page| page.regions.iter())
        .map(|region| region.items.len())
        .sum();
    println!(
        "  Rust PSM: {} pages, {} boxes, stable {} -> {}",
        layout.psm.pages.len(),
        boxed,
        layout.stable,
        layout_path.display()
    );
    summarize_diagnostics("  PSM diagnostics", &layout.psm.diagnostics);

    let options = RenderOptions {
        font_paths: pipeline.resolved_font_paths_for_renderer(),
        ..RenderOptions::default()
    };
    let render = pipeline
        .render_with_options(&xml, &metadata, &options)
        .expect("Rust pipeline renders the OIML fixture");
    fs::write(&pdf_path, &render.bytes).expect("write Rust PDF");
    println!(
        "  Rust PDF: {} bytes -> {}",
        render.bytes.len(),
        pdf_path.display()
    );
    summarize_diagnostics("  renderer diagnostics", &render.diagnostics);

    let diff = PdfDiff::new(
        pdf_path.to_string_lossy().into_owned(),
        reference.to_string_lossy().into_owned(),
    );
    let result = diff.call();
    print_pdf_diff(&result);
    print_pixel_diff(&pdf_path, &reference);
    print_reference_round_trip(&reference, &output_dir);
    compare_layout_json(&layout_json, &oracle_layout_path());

    let threshold = min_similarity();
    println!(
        "OIML parity gate: overall similarity {:.2}% (threshold {:.0}%)",
        result.overall_similarity * 100.0,
        threshold * 100.0
    );
    assert!(
        result.overall_similarity >= threshold,
        "OIML parity overall similarity {:.2}% is below the gate threshold {:.2}% (override with ARROLIO_OIML_MIN_SIMILARITY)",
        result.overall_similarity * 100.0,
        threshold * 100.0
    );
}
