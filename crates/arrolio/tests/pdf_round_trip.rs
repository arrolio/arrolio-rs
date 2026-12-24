use std::fs;
use std::path::PathBuf;

use arrolio::harness::pdf_diff::PdfDiff;
use arrolio::harness::pixel_diff::{pdftoppm_available, PixelDiff};
use arrolio::harness::text_extractor::pdftotext_available;

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

#[test]
fn reference_pdf_round_trips_through_eikogram_pdf() {
    if !pdftotext_available() {
        return;
    }
    let reference = home_dir().join("src/mn/mn-samples-oiml/_site/documents/r060/1/document.pdf");
    let Ok(bytes) = fs::read(&reference) else {
        return;
    };
    let emitted = arrolio::pdf_round_trip::round_trip(&bytes).expect("reference PDF round-trips");
    let output = std::env::temp_dir().join(format!(
        "arrolio-reference-roundtrip-{}.pdf",
        std::process::id()
    ));
    fs::write(&output, &emitted).expect("round-trip PDF writes");
    let diff = PdfDiff::new(
        output.to_string_lossy().into_owned(),
        reference.to_string_lossy().into_owned(),
    )
    .call();
    println!(
        "reference PDF round-trip: overall {:.2}% ({} vs {} pages)",
        diff.overall_similarity * 100.0,
        diff.ours_pages,
        diff.theirs_pages
    );
    assert_eq!(
        diff.overall_similarity, 1.0,
        "round-trip must preserve extracted text"
    );
    if pdftoppm_available() {
        let pixel = PixelDiff::new(
            output.to_string_lossy().into_owned(),
            reference.to_string_lossy().into_owned(),
        )
        .call();
        println!(
            "reference PDF round-trip pixel diff: overall {:.2}%",
            pixel.overall_similarity * 100.0
        );
        assert_eq!(
            pixel.overall_similarity, 1.0,
            "round-trip must preserve rendered pages"
        );
    }
    let _ = fs::remove_file(&output);
}
