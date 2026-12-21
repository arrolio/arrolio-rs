//! OIML r060/1 via the XSL-FO front end (design 08 acceptance).
//!
//! Compiles the isodoc XSL-FO output of OIML r060/1 through the FO front
//! end, lays the compiled flowables out with the multi-pass resolver (so
//! `fo:page-number-citation` and `fo:retrieve-table-marker` placeholders
//! resolve), renders the result to PDF and compares it against the mn2pdf
//! reference PDF. The design acceptance is the 28-page document at no less
//! than the 68.92% baseline parity.
//!
//! Also acts as the isodoc coverage gate: every element and property the
//! isodoc FO output uses must map to the model or produce a typed
//! `ARO-FO-*` diagnostic — the OIML document compiles with zero
//! diagnostics.
//!
//! Fixtures may be overridden with:
//!
//! * `ARROLIO_OIML_FO` — FO fixture (defaults to the local mn-samples
//!   collection output);
//! * `ARROLIO_OIML_REFERENCE` — mn2pdf reference PDF;
//! * `ARROLIO_OIML_FO_OUTPUT_DIR` — where the rendered PDF is written.
//!
//! When the local fixtures or `pdftotext` are absent the test prints a
//! skip message and returns early.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use arrolio::common::Direction;
use arrolio::flowables::Flowable;
use arrolio::fo;
use arrolio::harness::pdf_diff::PdfDiff;
use arrolio::harness::text_extractor::pdftotext_available;
use arrolio::pps::lower_psm;
use arrolio::psm::DocumentInfo;
use arrolio::render_pdf::{render_document_with_options, PdfPage, RenderOptions};

const MIN_SIMILARITY: f64 = 0.6892;
const EXPECTED_PAGES: usize = 28;

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn fo_fixture_path() -> PathBuf {
    env_path("ARROLIO_OIML_FO").unwrap_or_else(|| {
        home_dir().join(
            "src/mn/mn-samples-oiml/_site/documents/collection-output/R060-1_OIML R 60-1.pdf.fo.xml",
        )
    })
}

fn reference_path() -> PathBuf {
    env_path("ARROLIO_OIML_REFERENCE").unwrap_or_else(|| {
        home_dir().join("src/mn/mn-samples-oiml/_site/documents/r060/1/document.pdf")
    })
}

fn output_dir() -> PathBuf {
    env_path("ARROLIO_OIML_FO_OUTPUT_DIR")
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("oiml_fo"))
}

fn count_leaf_flowables(flowables: &[Flowable]) -> usize {
    flowables
        .iter()
        .map(|flowable| match flowable {
            Flowable::Group(group) => count_leaf_flowables(&group.parts),
            Flowable::Figure(figure) => count_leaf_flowables(&figure.parts),
            _ => 1,
        })
        .sum()
}

#[test]
fn oiml_r060_1_via_xsl_fo_matches_current_path() {
    let fo_fixture = fo_fixture_path();
    let reference = reference_path();
    let missing: Vec<(&str, &Path)> = [
        ("FO fixture", fo_fixture.as_path()),
        ("reference PDF", reference.as_path()),
    ]
    .into_iter()
    .filter(|(_, path)| !path.exists())
    .collect();
    if !missing.is_empty() {
        println!("OIML FO front end: skipping — local fixtures not found:");
        for (label, path) in missing {
            println!("  {label}: {}", path.display());
        }
        return;
    }
    if !pdftotext_available() {
        println!("OIML FO front end: skipping — pdftotext is not available on PATH");
        return;
    }

    let xml = fs::read_to_string(&fo_fixture).expect("read OIML FO fixture");
    let compiled = fo::compile(&xml).expect("OIML FO compiles");
    assert!(
        compiled.diagnostics.is_empty(),
        "isodoc FO coverage: expected no diagnostics, got {:?}",
        compiled
            .diagnostics
            .iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
            .collect::<Vec<_>>()
    );
    assert!(
        count_leaf_flowables(&compiled.flowables) > 400,
        "expected the full document flow, got {} flowables",
        count_leaf_flowables(&compiled.flowables)
    );

    let outcome = fo::layout_compiled(
        &compiled,
        Some("document:right"),
        DocumentInfo {
            id: None,
            title: "OIML R 60-1".to_string(),
            lang: "en".to_string(),
            direction: Direction::Ltr,
        },
    )
    .expect("FO layout succeeds");
    assert!(
        outcome.is_stable(),
        "FO layout did not converge after {} passes",
        outcome.convergence.passes
    );
    let psm = &outcome.document;
    assert_eq!(
        psm.pages.len(),
        EXPECTED_PAGES,
        "OIML FO layout page count (diagnostics: {:?})",
        psm.diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.clone())
            .collect::<Vec<_>>()
    );

    let pps = lower_psm(psm);
    let pdf_pages: Vec<PdfPage<'_>> = pps
        .iter()
        .zip(psm.pages.iter())
        .map(|(presentation, page)| PdfPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect();
    let options = RenderOptions {
        font_paths: fo::compiled_font_paths(&compiled),
        ..RenderOptions::default()
    };
    let bytes = render_document_with_options(&pdf_pages, None, &[], &options)
        .expect("render FO-laid-out document");

    let output_dir = output_dir();
    fs::create_dir_all(&output_dir).expect("create OIML FO output directory");
    let pdf_path = output_dir.join("oiml-fo.pdf");
    fs::write(&pdf_path, &bytes).expect("write FO PDF");

    let diff = PdfDiff::new(
        pdf_path.to_string_lossy().into_owned(),
        reference.to_string_lossy().into_owned(),
    )
    .call();
    println!(
        "OIML FO front end: {:.2}% similarity across {} pages (reference {} pages, threshold {:.2}%)",
        diff.overall_similarity * 100.0,
        diff.ours_pages,
        diff.theirs_pages,
        MIN_SIMILARITY * 100.0
    );
    assert_eq!(diff.ours_pages, EXPECTED_PAGES);
    assert_eq!(diff.theirs_pages, EXPECTED_PAGES);
    assert!(
        diff.overall_similarity >= MIN_SIMILARITY,
        "OIML FO parity {:.2}% is below the {:.2}% baseline",
        diff.overall_similarity * 100.0,
        MIN_SIMILARITY * 100.0
    );

    // Coverage: the OIML FO uses the standard FO vocabulary with FOP
    // extensions and MathML/SVG inline objects; all of it maps without
    // diagnostics and produces the expected flow kinds.
    let mut kinds: BTreeMap<&'static str, usize> = BTreeMap::new();
    fn count_kinds(flowables: &[Flowable], kinds: &mut BTreeMap<&'static str, usize>) {
        for flowable in flowables {
            let kind = match flowable {
                Flowable::Text(_) => "text",
                Flowable::Heading(_) => "heading",
                Flowable::Group(_) => "group",
                Flowable::Figure(_) => "figure",
                Flowable::Image(_) => "image",
                Flowable::Table(_) => "table",
                Flowable::List(_) => "list",
                Flowable::PageSequence(_) => "sequence",
                Flowable::PageBreak(_) => "page_break",
                Flowable::FootnoteMarker(_) => "footnote",
                _ => "other",
            };
            *kinds.entry(kind).or_insert(0) += 1;
            match flowable {
                Flowable::Group(group) => count_kinds(&group.parts, kinds),
                Flowable::Figure(figure) => count_kinds(&figure.parts, kinds),
                _ => {}
            }
        }
    }
    count_kinds(&compiled.flowables, &mut kinds);
    for expected in ["text", "table", "list", "image", "sequence"] {
        assert!(
            kinds.get(expected).copied().unwrap_or(0) > 0,
            "expected {expected} flowables, got {kinds:?}"
        );
    }
}
