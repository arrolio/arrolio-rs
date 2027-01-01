//! Flavor XSLT -> XSL-FO -> PDF parity gate.
//!
//! Drives the Java-free pipeline (`arrolio::xslt::transform` then
//! `arrolio::fo_pdf::render_pdf`) on real Metanorma flavor corpora and
//! compares the rendered PDF with the frozen mn2pdf reference PDF using the
//! shared paragraph-similarity diff.
//!
//! The corpus is external flavor data, so each flavor is enabled through
//! environment variables and skips cleanly when they are absent:
//!
//! * `ARROLIO_XSLT_PARITY_<FLAVOR>_XML` — presentation XML input;
//! * `ARROLIO_XSLT_PARITY_<FLAVOR>_XSL` — composite stylesheet (base + flavor);
//! * `ARROLIO_XSLT_PARITY_<FLAVOR>_PDF` — reference PDF (mn2pdf output);
//! * `ARROLIO_XSLT_PARITY_<FLAVOR>_PAGE_MASTER` — page master (default
//!   `document:right` for the ISO/IHO-derived layouts);
//! * `ARROLIO_XSLT_PARITY_<FLAVOR>_MIN_SIMILARITY` — gate threshold override;
//! * `ARROLIO_XSLT_PARITY_FONT_DIRS` — colon-separated font directories
//!   (defaults to `$HOME/.fontist/fonts` when present);
//! * `ARROLIO_XSLT_PARITY_OUT` — output directory for rendered PDFs.
//!
//! `<FLAVOR>` is one of `OIML`, `IALA`, `EVS`, `WMO`, `ELF`.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use arrolio::fo_pdf::{render_pdf, FoRenderOptions};
use arrolio::harness::pdf_diff::PdfDiff;
use arrolio::harness::text_extractor::pdftotext_available;
use arrolio::xslt::transform;

const DEFAULT_MIN_SIMILARITY: f64 = 0.6892;

struct FlavorCase {
    name: &'static str,
    min_similarity: f64,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
}

fn output_dir() -> PathBuf {
    env_path("ARROLIO_XSLT_PARITY_OUT")
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("xslt_flavor_parity"))
}

fn font_dirs() -> Vec<PathBuf> {
    if let Some(raw) = std::env::var_os("ARROLIO_XSLT_PARITY_FONT_DIRS") {
        return raw
            .to_string_lossy()
            .split(':')
            .filter(|entry| !entry.is_empty())
            .map(PathBuf::from)
            .collect();
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home.map(|dir| dir.join(".fontist").join("fonts"))
        .filter(|dir| dir.is_dir())
        .into_iter()
        .collect()
}

fn run_flavor(case: &FlavorCase) {
    let prefix = format!("ARROLIO_XSLT_PARITY_{}", case.name);
    let (Some(xml_path), Some(xsl_path), Some(reference_path)) = (
        env_path(&format!("{prefix}_XML")),
        env_path(&format!("{prefix}_XSL")),
        env_path(&format!("{prefix}_PDF")),
    ) else {
        println!(
            "{} XSLT parity: skipping - set {prefix}_XML, {prefix}_XSL and {prefix}_PDF to enable",
            case.name
        );
        return;
    };
    if !pdftotext_available() {
        println!(
            "{} XSLT parity: skipping - pdftotext is not available on PATH",
            case.name
        );
        return;
    }
    let xml = fs::read_to_string(&xml_path).expect("read presentation XML");
    let xsl = fs::read_to_string(&xsl_path).expect("read composite stylesheet");
    let transformed = transform(&xml, &xsl, &BTreeMap::new()).expect("XSLT transform succeeds");
    println!(
        "{} XSLT parity: FO output {} bytes ({} transform diagnostics)",
        case.name,
        transformed.output.len(),
        transformed.diagnostics.len()
    );

    let page_master = std::env::var(format!("{prefix}_PAGE_MASTER"))
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| Some("document:right".to_string()));
    let options = FoRenderOptions {
        page_master,
        font_dirs: font_dirs(),
        ..FoRenderOptions::default()
    };
    let report = render_pdf(&transformed.output, &options).expect("FO -> PDF render succeeds");
    let out_dir = output_dir();
    fs::create_dir_all(&out_dir).expect("create parity output directory");
    let output_path: PathBuf = out_dir.join(format!("{}.pdf", case.name.to_lowercase()));
    fs::write(&output_path, &report.bytes).expect("write rendered PDF");
    let errors = report
        .diagnostics
        .iter()
        .filter(|diagnostic| matches!(diagnostic.severity, arrolio::diagnostics::Severity::Error))
        .count();
    println!(
        "{} XSLT parity: {} pages, {} diagnostics ({} errors) -> {}",
        case.name,
        report.pps.len(),
        report.diagnostics.len(),
        errors,
        output_path.display()
    );
    assert_eq!(errors, 0, "{} FO render must not report errors", case.name);

    let pdf_diff = PdfDiff::new(
        output_path.to_string_lossy().into_owned(),
        reference_path.to_string_lossy().into_owned(),
    );
    let diff = pdf_diff.call();
    let threshold = std::env::var(format!("{prefix}_MIN_SIMILARITY"))
        .ok()
        .and_then(|value| value.trim().parse::<f64>().ok())
        .unwrap_or(case.min_similarity);
    println!(
        "{} XSLT parity: {:.2}% similarity (ours {} pages, reference {} pages, threshold {:.2}%)",
        case.name,
        diff.overall_similarity * 100.0,
        diff.ours_pages,
        diff.theirs_pages,
        threshold * 100.0
    );
    assert!(
        diff.overall_similarity >= threshold,
        "{} XSLT pipeline parity {:.2}% is below the {:.2}% gate; report:\n{}",
        case.name,
        diff.overall_similarity * 100.0,
        threshold * 100.0,
        pdf_diff.report_with_limit(2)
    );
}

#[test]
fn oiml_flavor_xslt_to_pdf_parity() {
    run_flavor(&FlavorCase {
        name: "OIML",
        min_similarity: DEFAULT_MIN_SIMILARITY,
    });
}

#[test]
fn iala_flavor_xslt_to_pdf_parity() {
    run_flavor(&FlavorCase {
        name: "IALA",
        min_similarity: DEFAULT_MIN_SIMILARITY,
    });
}

#[test]
fn evs_flavor_xslt_to_pdf_parity() {
    run_flavor(&FlavorCase {
        name: "EVS",
        min_similarity: DEFAULT_MIN_SIMILARITY,
    });
}

#[test]
fn wmo_flavor_xslt_to_pdf_parity() {
    run_flavor(&FlavorCase {
        name: "WMO",
        min_similarity: DEFAULT_MIN_SIMILARITY,
    });
}

#[test]
fn elf_flavor_xslt_to_pdf_parity() {
    run_flavor(&FlavorCase {
        name: "ELF",
        min_similarity: DEFAULT_MIN_SIMILARITY,
    });
}
